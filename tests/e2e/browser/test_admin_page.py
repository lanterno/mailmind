"""The install's admin page in Chromium, signed in through the fake provider (fakes/oidc_server.py), which lists its
people as Stalwart's directory does: ada, given Stalwart's built-in Admin role, finds the page beside Sign out, with
each person's room and AI limit, the install's AI key and the waiting period, and a link to Stalwart's own admin page
for adding and removing people; bob, who holds no role, is offered none of it.

Who is an admin is kept for a minute and the served program's clock is frozen, so each test gives the role before
anyone signs in.
"""
import pytest
from playwright.sync_api import expect

import conftest
import guard
import served
from fakes.oidc_server import FakeOIDC

pytestmark = pytest.mark.browser

ADA = "ada@example.test"
BOB = "bob@example.test"
KEY = "sk-ant-api03-admin-page-for-tests"            # fictional


@pytest.fixture
def webmail(built, tmp_path_factory):
    # The install's read-only API key, sealed as install.sh seals it, which the directory is listed with.
    guard.KEYCHAIN.add("stalwart-api-key", FakeOIDC.API_KEY, replace=True)
    with served.served_people(built, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


@pytest.fixture
def browser(chromium):
    ctx = chromium.new_context(locale="en-US", timezone_id="UTC", viewport={"width": 1280, "height": 800})
    yield ctx
    ctx.close()


def signed_in(browser, webmail, email, answered):
    """The webmail's page with `email` signed in through the provider, the top bar drawn, once the page has asked the
    install's admin route and been answered `answered`."""
    page = browser.new_page()
    page.goto(webmail.origin + "/")
    provider = webmail.provider
    page.wait_for_url(provider.issuer + "/login?**")
    page.fill("input[name=accountName]", email)
    page.fill("input[name=accountSecret]", provider.people[email].password)
    with page.expect_response(lambda r: r.url == webmail.origin + "/api/admin/people") as asked:
        page.click("button[type=submit]")
    assert asked.value.status == answered
    expect(page.locator("#signedInAs")).to_have_text(email)
    return page


def admin_page(page):
    page.locator("#adminBtn").click()
    dialog = page.get_by_role("dialog", name="The install’s people")
    expect(dialog).to_be_visible()
    return dialog


def test_the_admin_sees_the_install_people_and_where_stalwart_adds_and_removes_them(browser, webmail):
    webmail.provider.make_admin(ADA)
    page = signed_in(browser, webmail, ADA, 200)
    dialog = admin_page(page)
    people = dialog.get_by_role("table", name="People")
    expect(people.locator("tbody tr")).to_have_count(2)
    ada, bob = people.locator(f'tr[data-email="{ADA}"]'), people.locator(f'tr[data-email="{BOB}"]')
    expect(ada.locator(".adm-tag")).to_have_text("Admin")
    expect(ada.locator(".adm-mail")).to_have_text("Open")
    expect(bob.locator(".adm-tag")).to_have_count(0)
    expect(bob.locator(".adm-mail")).to_have_text("Not open now")
    expect(bob.locator(".adm-spent")).to_have_text("Not known while their mail isn’t open")

    link = dialog.locator("#admStalwartLink")
    expect(link).to_have_attribute("href", webmail.provider.issuer + "/admin")
    expect(link).to_have_attribute("target", "_blank")
    expect(dialog.locator("#admStalwart")).to_contain_text("Stalwart’s own admin login and its two-factor code")

    page.keyboard.press("Escape")
    expect(dialog).to_have_count(0)


def test_the_admin_sets_a_limit_the_ai_key_and_the_waiting_period(browser, webmail):
    webmail.provider.make_admin(ADA)
    page = signed_in(browser, webmail, ADA, 200)
    dialog = admin_page(page)

    limit = dialog.get_by_label(f"Daily AI limit for {BOB}, in dollars")
    expect(limit).to_have_value("")
    limit.fill("40")
    dialog.locator(f'tr[data-email="{BOB}"]').get_by_role("button", name="Set").click()
    expect(page.locator("#toast")).to_have_text(f"{BOB} may spend $40 on AI a day")
    expect(limit).to_have_value("40")

    expect(dialog.locator("#admKeyState")).to_contain_text("No key is kept, so AI is off for everyone.")
    dialog.locator("#admKey").fill(KEY)
    dialog.get_by_role("button", name="Keep key").click()
    expect(dialog.locator("#admKeyState")).to_contain_text("A key is kept: everyone’s AI uses it.")
    expect(dialog.locator("#admKey")).to_have_value("")
    assert KEY not in page.content()

    retention = dialog.locator("#admRetention")
    expect(retention).to_have_value("30")
    retention.fill("3")
    dialog.locator("#admRetentionBox").get_by_role("button", name="Set").click()
    expect(dialog.locator("#admRetentionBox [role=alert]")).to_contain_text("at least 7 days")
    retention.fill("14")
    dialog.locator("#admRetentionBox").get_by_role("button", name="Set").click()
    expect(page.locator("#toast")).to_have_text("A removed person’s mail is kept 14 days")

    # What was set is what the install's routes now say, read again from the page's own origin.
    said = page.evaluate("fetch('/api/admin/people').then((r) => r.json())")
    assert said["retention_days"] == 14
    assert said["ai_key_set"] is True
    assert next(p for p in said["people"] if p["email"] == BOB)["ai_daily_limit_usd"] == 40


def test_a_person_who_isnt_an_admin_is_offered_no_admin_page(browser, webmail):
    page = signed_in(browser, webmail, BOB, 403)
    expect(page.locator("#signOutBtn")).to_be_visible()
    expect(page.locator("#adminBtn")).to_have_count(0)
    expect(page.get_by_role("dialog", name="The install’s people")).to_have_count(0)
    assert page.evaluate("fetch('/api/admin/people').then((r) => r.status)") == 403
    expect(page.locator("#adminBtn")).to_have_count(0)

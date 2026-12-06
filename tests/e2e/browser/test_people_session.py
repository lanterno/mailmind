"""The webmail's page in Chromium, signed in through the fake provider (fakes/oidc_server.py): it says who is signed in,
a session ended on the server sends the page to sign in and back to where it was, and Sign out ends the session and goes
on to the provider's own sign-out, as the page's policy lets its one form go there.
"""
import pytest

import conftest
import served
from app_client import AppClient

pytestmark = pytest.mark.browser

SESSION = "__Host-mm_session"
ADA = "ada@example.test"


@pytest.fixture
def webmail(built, tmp_path_factory):
    with served.served_people(built, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


@pytest.fixture
def browser(chromium):
    ctx = chromium.new_context(locale="en-US", timezone_id="UTC", viewport={"width": 1280, "height": 800})
    yield ctx
    ctx.close()


def sign_in_at_provider(page, webmail):
    """The provider's sign-in page, which the browser is on or on its way to, filled in as ada."""
    provider = webmail.provider
    page.wait_for_url(provider.issuer + "/login?**")
    page.fill("input[name=accountName]", ADA)
    page.fill("input[name=accountSecret]", provider.people[ADA].password)
    page.click("button[type=submit]")


def opened_signed_in(browser, webmail, path):
    """A page at `path` on the webmail, with ada signed in on the way, and the top bar drawn."""
    page = browser.new_page()
    page.goto(webmail.origin + path)
    sign_in_at_provider(page, webmail)
    page.wait_for_url(webmail.origin + path)
    page.locator("#composeBtn").wait_for()
    return page


def session_of(browser, webmail):
    return {c["name"]: c["value"] for c in browser.cookies(webmail.origin)}.get(SESSION)


def test_the_page_says_who_is_signed_in(browser, webmail):
    page = opened_signed_in(browser, webmail, "/documents")
    who = page.locator("#signedInAs")
    who.wait_for()
    assert who.inner_text() == ADA
    assert page.locator("#signOutBtn").is_visible()


def test_a_session_ended_on_the_server_sends_the_page_to_sign_in_and_back_to_where_it_was(browser, webmail):
    page = opened_signed_in(browser, webmail, "/documents")
    page.locator("#signedInAs").wait_for()
    first = session_of(browser, webmail)
    assert first
    # The session ends on the server while the page is open: its event stream with it, and the page asks why.
    elsewhere = AppClient(webmail.port)
    elsewhere.cookies[SESSION] = first
    elsewhere.csrf = page.locator('meta[name="csrf"]').get_attribute("content")
    assert elsewhere.sign_out().status == 303
    # The page goes to sign in, keeping where it was, and comes back there signed in again.
    sign_in_at_provider(page, webmail)
    page.wait_for_url(webmail.origin + "/documents")
    page.locator("#signedInAs").wait_for()
    second = session_of(browser, webmail)
    assert second and second != first
    assert page.evaluate("async () => (await fetch('/api/accounts')).status") == 200


def test_sign_out_ends_the_session_and_goes_on_to_the_providers_sign_out(browser, webmail):
    page = opened_signed_in(browser, webmail, "/documents")
    blocked = []
    page.on("console", lambda m: blocked.append(m.text) if "Content Security Policy" in m.text else None)
    signed_in = session_of(browser, webmail)
    page.locator("#signOutBtn").click()
    # On to the provider's sign-out, back to the webmail, and from there to sign in again: nobody is signed in.
    page.wait_for_url(webmail.provider.issuer + "/login?**")
    assert "/auth/logout" in webmail.provider.paths("GET"), "the provider's own sign-out wasn't reached"
    assert blocked == [], blocked
    assert session_of(browser, webmail) is None, "the session's cookie is cleared"
    gone = AppClient(webmail.port)
    gone.cookies[SESSION] = signed_in
    assert gone.get("/api/accounts").status == 401, "the session ended on the server"

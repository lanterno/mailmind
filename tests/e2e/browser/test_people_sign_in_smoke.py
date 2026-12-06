"""A webmail install in Chromium: the browser signs in through the fake provider's own page (fakes/oidc_server.py) and
keeps the session's cookie, `__Host-mm_session` with Secure, on http://127.0.0.1, which Chromium counts as a
potentially trustworthy origin. The suites reach an install on loopback, so this is what lets every browser test of the
webmail use the cookie an install uses.
"""
import pytest

import conftest
import served

pytestmark = pytest.mark.browser

SESSION = "__Host-mm_session"


@pytest.fixture
def webmail(built, tmp_path_factory):
    with served.served_people(built, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def test_chromium_signs_in_through_the_provider_and_keeps_the_session_cookie(chromium, webmail):
    provider = webmail.provider
    ctx = chromium.new_context(locale="en-US", timezone_id="UTC")
    try:
        page = ctx.new_page()
        # The page asks to sign in first, and the browser goes on to the provider's sign-in.
        page.goto(webmail.origin + "/")
        page.wait_for_url(provider.issuer + "/login?**")
        page.fill("input[name=accountName]", "ada@example.test")
        page.fill("input[name=accountSecret]", provider.people["ada@example.test"].password)
        page.click("button[type=submit]")
        # Back on the webmail's page, which may already have put its place in the URL (`/p/<id>`).
        home = webmail.origin + "/"
        page.wait_for_url(lambda url: url.startswith(home))
        cookies = {c["name"]: c for c in ctx.cookies(webmail.origin)}
        assert SESSION in cookies, f"Chromium kept no session cookie: {sorted(cookies)}"
        assert cookies[SESSION]["secure"] and cookies[SESSION]["httpOnly"]
        assert [name for name in cookies if name.startswith("__Host-mm_flow_")] == [], "the sign-in's cookie is cleared"
        # The page is the person's: it carries their session's token, and its own requests are answered.
        token = page.locator('meta[name="csrf"]').get_attribute("content")
        assert token and token != "__CSRF_TOKEN__"
        asked = page.evaluate("async () => (await fetch('/api/accounts')).status")
        assert asked == 200
        # A reload keeps them signed in: the cookie stuck, so the page isn't sent to sign in again.
        page.reload()
        assert page.url.startswith(home) and not page.url.startswith(home + "auth/"), page.url
        assert not page.url.startswith(provider.issuer + "/"), page.url
        assert page.evaluate("async () => (await fetch('/api/accounts')).status") == 200
    finally:
        ctx.close()

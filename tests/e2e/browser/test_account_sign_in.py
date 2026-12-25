"""Signing in to a connection with its provider from Settings, in the browser: the provider's page opens in a tab of its own
(a stand-in for Microsoft's, fakes/microsoft_sign_in.py), and the connection is there once the person comes back. What the
server says of each trouble is tests/api/test_http_account_sign_in.py's."""
import pytest
from playwright.sync_api import expect

from fixtures import world as w

pytestmark = pytest.mark.browser

DEE = "dee@outlook.com"


@pytest.fixture
def mailbox(world):
    world.server.add_account(DEE, password="no password opens it")
    world.server.deliver(DEE, "INBOX", w.variant("ada-inbox-03-newsletter.eml", Message_ID="<dee-1@example.test>", To=DEE))
    return world


def settings(page):
    page.goto(f"/m/{w.ADA}/INBOX")
    page.locator("#settingsBtn").click()
    return page.get_by_role("dialog", name="Email connections")


def adding(page, microsoft):
    # The tests' browser reaches the app alone: this one goes to the sign-in's page too, which sends it back.
    page.pw.context.route(microsoft.url + "/authorize?*", lambda route: route.continue_())
    dialog = settings(page)
    dialog.get_by_role("button", name="+ Add a connection").click()
    dialog.get_by_label("Email", exact=True).fill(DEE)
    expect(dialog.get_by_role("button", name="Sign in with Microsoft")).to_be_visible()
    return dialog


def signs_in(page, dialog, button="Sign in with Microsoft"):
    with page.pw.context.expect_page() as opened:
        dialog.get_by_role("button", name=button).click()
    return opened.value


def test_an_outlook_address_signs_in_in_a_tab_of_its_own_and_its_mail_comes(page, app, microsoft, mailbox):
    dialog = adding(page, microsoft)
    # Neither a password nor a server is asked for, nor which kind of account it is.
    expect(dialog.get_by_role("button", name="Other IMAP", exact=True)).to_have_count(0)
    for label in ("Password", "Host", "Outgoing host"):
        expect(dialog.get_by_label(label, exact=True)).to_have_count(0)
    expect(dialog.get_by_role("button", name="Save connection")).to_have_count(0)
    expect(dialog.locator(".set-note")).to_contain_text("MailMind never sees your password")
    expect(dialog.get_by_role("link", name="How to turn on IMAP at Outlook.com")).to_be_visible()
    dialog.get_by_label("Alias (optional)").fill("Dee")
    tab = signs_in(page, dialog)
    expect(tab.locator("body")).to_contain_text("You’re signed in.")
    row = dialog.locator(f'.set-row[data-email="{DEE}"]')
    expect(row.locator(".nm")).to_have_text("Dee")
    expect(row.locator(".set-cred")).to_have_text("signed in with Microsoft")
    expect(row.locator(".set-tested .set-status")).to_have_text("✓ Connected")
    assert page.problems == [], page.problems


def test_signing_in_as_someone_else_says_what_to_check_with_the_page_that_helps_once(page, app, microsoft, mailbox):
    microsoft.person = "zed@outlook.com"
    dialog = adding(page, microsoft)
    signs_in(page, dialog)
    expect(dialog.get_by_role("alert").filter(has_text="Sign in again, with this address")).to_be_visible()
    expect(dialog.get_by_role("link", name="How to turn on IMAP at Outlook.com")).to_have_count(1)


def test_a_person_who_says_no_is_told_so_and_may_try_again(page, app, microsoft, mailbox):
    microsoft.says = "access_denied"
    dialog = adding(page, microsoft)
    expect(signs_in(page, dialog).locator("body")).to_contain_text("You weren’t signed in.")
    expect(dialog.get_by_role("alert").filter(has_text="You didn't sign in")).to_be_visible()
    microsoft.says = None
    signs_in(page, dialog)
    expect(dialog.locator(f'.set-row[data-email="{DEE}"]')).to_be_visible()


def test_a_sign_in_stopped_or_left_is_over(page, app, microsoft, mailbox):
    dialog = adding(page, microsoft)
    page.pw.context.route(microsoft.url + "/authorize?*", lambda route: route.fulfill(body="Microsoft's page, still open"))
    signs_in(page, dialog)
    expect(dialog.get_by_text("Sign in on Microsoft’s page, then come back here.")).to_be_visible()
    dialog.get_by_role("button", name="Stop").click()
    expect(dialog.get_by_role("button", name="Sign in with Microsoft")).to_be_visible()


def test_a_connection_signed_in_to_is_edited_without_its_servers(page, app, microsoft, mailbox):
    dialog = adding(page, microsoft)
    signs_in(page, dialog)
    dialog.locator(f'.set-row[data-email="{DEE}"]').get_by_role("button", name="Edit").click()
    expect(dialog.get_by_text("Signed in with Microsoft. If it stops working, sign in again.")).to_be_visible()
    for label in ("Password", "Host", "Outgoing host"):
        expect(dialog.get_by_label(label, exact=True)).to_have_count(0)
    dialog.get_by_label("Alias (optional)").fill("Dee at home")
    dialog.get_by_role("button", name="Save connection").click()
    row = dialog.locator(f'.set-row[data-email="{DEE}"]')
    expect(row.locator(".nm")).to_have_text("Dee at home")
    expect(row.locator(".set-cred")).to_have_text("signed in with Microsoft")
    # Signing in again closes the form, and keeps what was typed in it.
    row.get_by_role("button", name="Edit").click()
    dialog.get_by_label("Alias (optional)").fill("Dee")
    signs_in(page, dialog, "Sign in again")
    expect(row.locator(".nm")).to_have_text("Dee")


def test_a_connection_whose_sign_in_ended_is_signed_in_again_from_its_row(page, app, microsoft, mailbox):
    dialog = adding(page, microsoft)
    signs_in(page, dialog)
    row = dialog.locator(f'.set-row[data-email="{DEE}"]')
    expect(row).to_be_visible()
    microsoft.end(DEE)
    mailbox.server.end_connections(DEE)
    app.post("/api/refresh", {})
    app.settle()
    row = settings(page).locator(f'.set-row[data-email="{DEE}"]')
    expect(row.locator(".set-health")).to_contain_text("Microsoft wants you to sign in again")
    signs_in(page, row, "Sign in again")
    expect(row.locator(".set-health.err")).to_have_count(0)

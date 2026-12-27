"""The webmail's Settings in Chromium, signed in through the fake provider (fakes/oidc_server.py): the page offers what the
shell says (GET /api/shell) and nothing only a person's own Mac has. No connection is added, the install's mailbox is
neither removed nor given a password, Proton and 1Password are never offered, and the AI tab has no provider menu, no
key field and no model on the install's machine. Nowhere does it name the Keychain or this Mac.
"""
import re

import pytest
from playwright.sync_api import expect

import conftest
import served

pytestmark = pytest.mark.browser

ADA = "ada@example.test"
MAC_WORDS = re.compile(r"Keychain|this Mac|Touch ID|mailmind\.config\.json")


@pytest.fixture
def webmail(built, tmp_path_factory):
    with served.served_people(built, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


@pytest.fixture
def page(chromium, webmail):
    ctx = chromium.new_context(locale="en-US", timezone_id="UTC", viewport={"width": 1280, "height": 800})
    page = ctx.new_page()
    page.goto(webmail.origin + "/")
    provider = webmail.provider
    page.wait_for_url(provider.issuer + "/login?**")
    page.fill("input[name=accountName]", ADA)
    page.fill("input[name=accountSecret]", provider.people[ADA].password)
    page.click("button[type=submit]")
    page.wait_for_url(webmail.origin + "/")
    page.locator("#signedInAs").wait_for()
    yield page
    ctx.close()


def settings(page):
    page.locator("#settingsBtn").click()
    dialog = page.get_by_role("dialog", name="Settings", exact=True)
    expect(dialog).to_be_visible()
    return dialog


def test_the_connections_offer_no_new_account_and_keep_the_install_mailbox(page):
    dialog = settings(page)
    expect(dialog.locator("#setSub")).to_have_text("Kept for you on this webmail’s server.")
    row = dialog.locator(f'.set-row[data-email="{ADA}"]')
    expect(row).to_have_count(1)
    expect(dialog.locator(".set-row")).to_have_count(1)
    expect(dialog.get_by_role("button", name="+ Add an account")).to_have_count(0)
    expect(row.get_by_role("button", name="Remove")).to_have_count(0)
    expect(dialog.get_by_text("Backup (.db)")).to_have_count(0)
    expect(row).not_to_contain_text(MAC_WORDS)

    row.get_by_role("button", name="Edit").click()
    form = dialog.locator(".set-form")
    expect(form.locator("#setAlias")).to_be_visible()
    expect(form.get_by_role("group", name="Type")).to_have_count(0)
    expect(form.get_by_role("group", name="Credential")).to_have_count(0)
    expect(form.get_by_label("Password", exact=True)).to_have_count(0)
    for absent in ("Proton", "1Password", "Env var", "Gmail"):
        expect(form.get_by_role("button", name=absent, exact=True)).to_have_count(0)
    expect(form).not_to_contain_text(MAC_WORDS)

    # What is the person's own still changes: the alias, sent back with the mailbox's settings as they stand.
    form.locator("#setAlias").fill("Ada at the office")
    form.get_by_role("button", name="Save account").click()
    expect(row.locator(".nm")).to_have_text("Ada at the office")


def test_the_ai_tab_offers_no_provider_key_or_model_on_the_install_machine(page):
    settings(page).get_by_role("tab", name="AI").click()
    dialog = page.get_by_role("dialog", name="Settings", exact=True)
    expect(dialog.locator("#setSub")).to_have_text("Kept for you on this webmail’s server. The AI key is the install’s, which its admin keeps.")
    if not dialog.get_by_role("checkbox", name="AI mode").is_checked():
        dialog.get_by_text("AI mode", exact=True).click()
    connection = dialog.locator("#aiConnection")
    expect(connection).to_be_visible()
    expect(connection.locator("#aiProviderFixed")).to_be_visible()
    expect(connection.locator("#aiProvider")).to_have_count(0)
    expect(connection.locator("#aiKey")).to_have_count(0)
    expect(connection.locator("#aiUrl")).to_have_count(0)
    expect(connection.locator("#aiInstallKey")).to_have_text("The install’s key is used, which its admin keeps.")
    expect(dialog.get_by_text("A model on this Mac")).to_have_count(0)
    expect(dialog.get_by_role("button", name="Look again")).to_have_count(0)
    expect(connection).not_to_contain_text(MAC_WORDS)
    # What AI mode sends, under its switch, names the server the person signs in to, not a Mac.
    expect(dialog.locator("#aiSends")).to_contain_text("Attachments never leave the server.")
    expect(dialog).not_to_contain_text(MAC_WORDS)

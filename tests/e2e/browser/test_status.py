"""The status pill, the help overlay and Settings."""
import json
import re
import zipfile

import pytest
from playwright.sync_api import expect

from fakes import anthropic_api as fa
from fixtures import world as w

pytestmark = pytest.mark.browser


def clean(page):
    assert page.problems == [], page.problems
    assert page.blocked == [], page.blocked


def until(page, check, what):
    for _ in range(100):
        if check():
            return
        page.wait_for_timeout(50)
    assert check(), what


def opened(page):
    page.goto("/")
    page.get_by_role("tab", name=re.compile("^Everything")).click()
    expect(page.get_by_role("option").first).to_be_visible()
    return page


def test_the_sync_menu_says_what_ai_cost_today_and_sync_now_syncs(page, app, world, ai):
    status, reply = fa.answer({"text": "the"})          # a call that read 3000 tokens and wrote 200: 1.6 cents
    ai.queue((status, {**reply, "usage": {"input_tokens": 3000, "output_tokens": 200}}))
    assert app.post("/api/ai/rewrite", {"op": "fix", "text": "teh"}).status == 200
    opened(page)
    page.locator("#statusBtn").click()
    menu = page.get_by_role("dialog", name="Sync status")
    expect(menu).to_contain_text("Claude (Anthropic) · claude-opus-5-5 · $0.02 of $15.00 today")
    expect(menu).to_contain_text("The sender, subject and opening text of each message in your Inbox go to Anthropic "
                                 "automatically, and more when you ask for something. Attachments never leave this Mac.")
    menu.get_by_role("button", name="Sync now").click()
    expect(page.locator("#statusTxt")).to_have_text("Syncing…")
    page.clock.run_for(4000)
    expect(page.locator("#toast")).to_contain_text("Sync complete")
    expect(page.locator("#statusTxt")).to_have_text(re.compile("^(Synced|Not synced)"))
    clean(page)


def test_reconcile_says_when_theres_nothing_to_do(page, world):
    opened(page)
    page.locator("#statusBtn").click()
    page.get_by_role("dialog", name="Sync status").get_by_role("button", name=re.compile("^Reconcile")).click()
    expect(page.locator("#toast")).to_contain_text("Nothing to reconcile")
    clean(page)


def test_an_account_that_cant_connect_says_so_and_settings_trusts_a_new_certificate(page, app, world):
    where = f"127.0.0.1:{world.server.port}"

    def bea(raw):
        return next(a for a in raw["accounts"] if a["email"] == w.BEA)
    with app.stopped():                                   # as if Bridge had been reinstalled
        raw = file_of(world)
        bea(raw)["tls_pins"] = {where: "sha256:" + "0" * 64}
        (world.dir / "mailmind.config.json").write_text(json.dumps(raw, indent=2))
    assert app.post("/api/refresh", {}).status == 200     # Sync now, which Bea's server fails
    app.settle()
    opened(page)
    page.locator("#settingsBtn").click()
    row = page.locator(f'.set-row[data-email="{w.BEA}"]')
    expect(row).to_contain_text("certificate changed")
    expect(row).to_contain_text("MailMind sent no password")
    row.get_by_role("button", name="Trust it").click()
    expect(row).to_contain_text("✓ Synced", timeout=10_000)
    assert bea(file_of(world))["tls_pins"] == {where: "sha256:" + world.server.cert_sha256}
    clean(page)


def test_settings_adds_edits_tests_and_removes_a_connection(page, world):
    opened(page)
    page.locator("#settingsBtn").click()
    dialog = page.get_by_role("dialog", name="Settings", exact=True)
    expect(dialog.locator(".set-row")).to_have_count(3)
    expect(dialog.locator("#exportPlan")).to_contain_text("messages")
    expect(dialog.locator("#exportPlan")).to_contain_text(re.compile(r" · \d+(\.\d)? (KB|MB) on this Mac$"))
    assert w.ADA in dialog.locator(".set-row").first.get_attribute("data-email")

    page.get_by_role("button", name="+ Add an account").click()
    expect(dialog.get_by_label("Email", exact=True)).to_be_focused()
    dialog.get_by_role("button", name="Save account").click()
    expect(dialog.locator(".err")).to_have_text("A valid email is required.")
    dialog.get_by_label("Email", exact=True).fill("dee@example.test")
    expect(dialog.get_by_role("button", name="Other IMAP", exact=True)).to_have_attribute("aria-pressed", "true")
    dialog.get_by_role("button", name="Save account").click()
    expect(dialog.locator(".err")).to_have_text("A host is required for an Other IMAP account.")
    dialog.get_by_label("Host", exact=True).fill("imap.example.test")
    dialog.get_by_role("button", name="Save account").click()
    expect(dialog.locator(".err")).to_have_text("Set a password (or 1Password ref / env var).")
    dialog.get_by_role("button", name="Cancel").click()
    expect(dialog.locator(".set-row")).to_have_count(3)

    row = dialog.locator(f'.set-row[data-email="{w.BEA}"]')
    row.get_by_role("button", name="Edit").click()
    dialog.get_by_label("Alias (optional)").fill("Bea at work")
    dialog.get_by_role("button", name="Save account").click()
    expect(row.locator(".nm")).to_have_text("Bea at work")

    row.get_by_role("button", name="Test").click()
    expect(row.locator(".set-status")).to_have_text(re.compile("Connected|✕"))

    row.get_by_role("button", name="Remove").click()
    expect(row.get_by_role("button", name="Confirm?")).to_be_visible()
    keep = row.get_by_label("Also delete its mail from this Mac")
    expect(keep).to_be_checked()                                    # on unless unticked
    expect(row).to_contain_text("Its mail on the server stays as it is.")
    backups = ("Copies of its mail in MailMind’s backups folder, beside its database, stay there until newer backups "
               "replace them as MailMind upgrades. To remove them now, delete the files in that folder.")
    expect(row).to_contain_text(backups)                            # an upgrade's copy still holds it (#60)
    keep.uncheck()
    expect(row).not_to_contain_text(backups)                        # its mail stays here, so nothing to say of copies
    keep.check()
    row.get_by_role("button", name="Confirm?").click()
    expect(row).to_have_count(0)
    clean(page)


def test_a_password_typed_into_settings_goes_to_the_keychain_and_never_to_the_file(page, world, fake_keychain):
    entry = world.add_account("dee@example.test", password="dee-password")       # its outgoing server's login too
    fake_keychain.delete("account:dee@example.test")      # what the fake server's own entry kept
    opened(page)
    page.locator("#settingsBtn").click()
    dialog = page.get_by_role("dialog", name="Settings", exact=True)
    page.get_by_role("button", name="+ Add an account").click()
    dialog.get_by_label("Email", exact=True).fill("dee@example.test")
    expect(dialog.get_by_role("button", name="Other IMAP", exact=True)).to_have_attribute("aria-pressed", "true")
    dialog.get_by_label("Host", exact=True).fill(entry["host"])
    dialog.get_by_label("Port", exact=True).fill(str(entry["port"]))
    dialog.get_by_role("group", name="Incoming server security").get_by_role("button", name="STARTTLS").click()
    dialog.get_by_label("Outgoing host").fill(entry["smtp_host"])
    dialog.get_by_label("Outgoing port").fill(str(entry["smtp_port"]))
    expect(dialog.get_by_text("Kept in your login Keychain, never in a file.")).to_be_visible()
    dialog.get_by_label("Password", exact=True).fill("dee-password")
    dialog.get_by_role("button", name="Save account").click()
    row = dialog.locator('.set-row[data-email="dee@example.test"]')
    expect(row).to_contain_text("in the Keychain")
    assert fake_keychain.find("account:dee@example.test") == "dee-password"
    written = next(a for a in file_of(world)["accounts"] if a["email"] == "dee@example.test")
    assert written["credential"] == {"keychain": "account:dee@example.test", "version": 1}
    assert "dee-password" not in (world.dir / "mailmind.config.json").read_text()
    row.get_by_role("button", name="Test").click()
    expect(row.locator(".set-status")).to_have_text("✓ Connected")
    clean(page)


def test_the_help_overlay_lists_the_keys_and_can_turn_single_keys_off(page, app, world):
    assert app.post("/api/preferences", {"ai_enabled": True}).status == 200     # AI mode on, with no key: off for want of one
    opened(page)
    page.keyboard.press("?")
    dialog = page.get_by_role("dialog", name="Keyboard")
    expect(dialog).to_contain_text("Next unread")
    expect(dialog).to_contain_text("written by Claude, chosen in Settings under AI; for now AI is off: "
                                   "there’s no key for Claude, and nothing is sent.")
    dialog.get_by_label(re.compile("Disable single-key shortcuts")).check()
    page.keyboard.press("Escape")
    expect(dialog).to_be_hidden()
    page.keyboard.press("c")                           # the setting took
    expect(page.locator("#cmpBody")).to_have_count(0)
    page.reload()
    expect(page.get_by_role("option").first).to_be_visible()
    page.keyboard.press("c")
    expect(page.locator("#cmpBody")).to_have_count(0)
    page.keyboard.press("?")                           # how you find the setting again, as on the page
    dialog.get_by_label(re.compile("Disable single-key shortcuts")).uncheck()
    clean(page)


LEGEND_ROWS = """gs => gs.flatMap(g => {
    const cells = [...g.children], rows = [];
    for (let i = 0; i < cells.length; i += 2) rows.push([[...cells[i].querySelectorAll('kbd')].map(k => k.textContent), cells[i + 1].textContent.trim()]);
    return rows;
})"""


def test_the_legend_comes_from_the_commands_and_names_keys_nothing_open_would_offer(page, world):
    opened(page)                                                 # the Inbox: no message open, nothing marked
    page.keyboard.press("?")
    dialog = page.get_by_role("dialog", name="Keyboard")
    expect(dialog).to_be_visible()
    keys = {words: k for k, words in dialog.locator(".g").evaluate_all(LEGEND_ROWS)}
    assert keys["Reply later"] == ["l"]                          # the key it never had
    assert keys["Archive"] == ["e"] and keys["Reply"] == ["r"]   # these need a message open
    assert keys["Delete"] == ["d", "#", "⌦", "⌫"]                 # every key the command takes
    assert keys["Next message"] == ["j", "↓"]
    assert keys["Save this search as a view"] == ["v"]           # only a search offers it
    assert keys["Commands"] == ["⌘K"]                            # no command owns this one
    go_to = next(words for k, words in dialog.locator(".g").evaluate_all(LEGEND_ROWS) if k[0] == "g")
    assert go_to.startswith("Go to folder") and "l reply later" in go_to and "i inbox" in go_to and "w waiting" in go_to
    page.keyboard.press("Escape")
    page.keyboard.press("g")
    expect(page.locator("#toast")).to_have_text(re.compile(r"Go to folder:.*i·.*·l$"))
    page.keyboard.press("Escape")
    clean(page)


def test_axe_finds_nothing_on_status_help_or_settings(page, world, every_theme):
    from axe_playwright_python.sync_playwright import Axe
    found = lambda: {v["id"]: [n["target"] for n in v["nodes"]] for v in Axe().run(page.pw, options={"iframes": False}).response["violations"]}
    opened(page)
    page.locator("#statusBtn").click()
    expect(page.get_by_role("dialog", name="Sync status")).to_be_visible()
    assert found() == {}
    page.keyboard.press("Escape")
    page.locator("#helpBtn").click()
    expect(page.get_by_role("dialog", name="Keyboard")).to_be_visible()
    assert found() == {}
    page.keyboard.press("Escape")
    page.locator("#settingsBtn").click()
    expect(page.locator(".set-row").first).to_be_visible()
    assert found() == {}
    page.get_by_role("button", name="+ Add an account").click()
    assert found() == {}
    page.get_by_role("button", name="Cancel").click()
    page.get_by_role("tab", name="General").click()
    expect(page.locator("#prefsBody")).to_be_visible()
    assert found() == {}
    page.get_by_role("tab", name="AI").click()
    expect(page.locator("#aiBody")).to_be_visible()
    assert found() == {}
    clean(page)


def test_with_no_accounts_the_welcome_offers_settings(page, app, world):
    page.pw.route(re.compile(r"/api/digest"), lambda route: route.fulfill(
        json={**app.get("/api/digest").json, "accounts": [], "send_accounts": []}))
    page.goto("/")
    expect(page.locator(".firstrun .fr-h")).to_have_text("Welcome to MailMind")
    page.locator("#frAdd").click()
    expect(page.locator("#setClose")).to_be_visible()
    clean(page)


# ── the Settings home and its Preferences ───────────────────────────────────────────────────────────────────────────


def file_of(world):
    return json.loads((world.dir / "mailmind.config.json").read_text())


def preferences_open(page):
    opened(page)
    page.locator("#settingsBtn").click()
    page.get_by_role("tab", name="General").click()
    dialog = page.get_by_role("dialog", name="Settings", exact=True)
    expect(dialog).to_be_visible()
    return dialog


def ai_open(page, app):
    """The AI tab, with AI mode turned on first: a fresh install starts with it off, and shows only its switch."""
    assert app.post("/api/preferences", {"ai_enabled": True}).status == 200
    opened(page)
    page.locator("#settingsBtn").click()
    page.get_by_role("tab", name="AI").click()
    dialog = page.get_by_role("dialog", name="Settings", exact=True)
    expect(dialog).to_be_visible()
    return dialog


def test_settings_places_stand_beside_each_other_and_esc_steps_back(page, world):
    opened(page)
    page.locator("#settingsBtn").click()
    dialog = page.get_by_role("dialog", name="Settings", exact=True)
    expect(dialog.locator(".set-row")).to_have_count(3)
    page.get_by_role("tab", name="General").click()
    expect(page.get_by_role("dialog", name="Settings", exact=True)).to_be_visible()
    expect(page.locator("#prefsBody")).to_contain_text("Theme")
    page.keyboard.press("ArrowDown")                       # the places are a column: down goes to the next
    expect(page.get_by_role("tab", name="Notifications")).to_have_attribute("aria-selected", "true")
    expect(page.locator("#notifyBody")).to_contain_text("Quiet hours")
    page.get_by_role("tab", name="Accounts").click()
    expect(dialog.locator(".set-row")).to_have_count(3)
    page.keyboard.press("Escape")
    expect(dialog).to_be_hidden()
    clean(page)


def test_a_preference_is_saved_to_the_file_and_outlives_a_browser_data_clear(page, world):
    dialog = preferences_open(page)
    dialog.get_by_role("button", name="Dusk").click()
    expect(page.locator("body")).to_have_class(re.compile("theme-dusk"))
    until(page, lambda: file_of(world).get("preferences", {}).get("theme") == "dusk", "the file holds the theme")
    page.pw.evaluate("localStorage.clear()")
    page.reload()
    expect(page.locator("body")).to_have_class(re.compile("theme-dusk"))
    clean(page)


def test_the_automatic_light_is_night_in_dark_mode_and_else_the_time_of_days(page, world):
    # A fresh install's light (#44): the page opens at noon, so Day, until this computer goes dark; a light chosen stays.
    body = page.locator("body")
    opened(page)
    assert page.pw.evaluate("JSON.parse(localStorage.getItem('mm_prefs')).theme") == "auto"
    expect(body).to_have_class(re.compile(r"\btheme-light\b"))
    expect(page.locator("#themeBtn")).to_have_attribute("aria-label", re.compile("^Theme: Automatic"))
    page.pw.emulate_media(color_scheme="dark")
    expect(body).not_to_have_class(re.compile(r"\btheme-light\b"))
    page.reload()                                   # theme.js paints the first frame on the same terms
    expect(body).not_to_have_class(re.compile(r"\btheme-light\b"))
    page.locator("#themeBtn").click()
    expect(page.locator("#toast")).to_have_text("Day theme")
    expect(body).to_have_class(re.compile(r"\btheme-light\b"))
    clean(page)


def test_a_page_opened_with_no_block_and_nothing_held_writes_no_block(page, app, world):
    with app.stopped():
        held = file_of(world)
        del held["preferences"]                     # the page fixture's, which keeps the guide off every other page
        (world.dir / "mailmind.config.json").write_text(json.dumps(held))
    page.goto(f"/m/{w.ADA}/Sent")                   # the Inbox would offer the guide, and having offered it is a write
    expect(page.locator("#rows")).to_be_visible()
    until(page, lambda: page.pw.evaluate("Boolean(localStorage.getItem('mm_prefs'))"), "the page read its preferences")
    assert "preferences" not in file_of(world)
    clean(page)


def test_what_a_browser_already_held_comes_into_the_file_once_and_is_then_gone(page, world):
    page.pw.add_init_script("""if (!sessionStorage.getItem('seeded')) {
      sessionStorage.setItem('seeded', '1');
      localStorage.setItem('mm_theme', 'dusk');
      localStorage.setItem('mm_nokeys', '1');
      localStorage.setItem('mm_read', '{"width":"wide","size":"xl","font":"mono"}');
      localStorage.setItem('mm_threadview', '0');
    }""")
    opened(page)
    until(page, lambda: page.pw.evaluate("localStorage.getItem('mm_nokeys') === null"), "the old key let go")
    held = file_of(world)["preferences"]
    assert held == {"guide_offered": True, "theme": "dusk", "single_keys": False, "read_width": "wide", "read_size": "xl", "read_font": "mono", "conversations": False}
    assert page.pw.evaluate("['mm_theme','mm_read','mm_threadview'].map(k => localStorage.getItem(k))") == [None, None, None]
    expect(page.locator("body")).to_have_class(re.compile("theme-dusk"))
    before = file_of(world)["preferences"]
    page.reload()
    expect(page.locator("body")).to_have_class(re.compile("theme-dusk"))
    page.keyboard.press("c")                     # still off
    expect(page.locator("#cmpBody")).to_have_count(0)
    assert file_of(world)["preferences"] == before      # not the whole file: an account's first connection pins its certificate
    clean(page)


def test_the_undo_send_window_is_set_in_preferences_and_held_to_its_bounds(page, world):
    dialog = preferences_open(page)
    field = dialog.get_by_label("Undo Send window, in seconds")
    expect(field).to_have_value("10")
    field.fill("30")
    field.press("Enter")
    until(page, lambda: file_of(world).get("preferences", {}).get("undo_send_seconds") == 30, "the file holds the window")
    field.fill("1")                                     # past the shortest: the field holds it there
    field.press("Enter")
    expect(field).to_have_value("5")
    until(page, lambda: file_of(world)["preferences"]["undo_send_seconds"] == 5, "the bound is what's kept")
    field.fill("9000")
    field.press("Enter")
    expect(field).to_have_value("60")
    until(page, lambda: file_of(world)["preferences"]["undo_send_seconds"] == 60, "the bound is what's kept")
    clean(page)


def padding_of(page):
    return page.locator("#rows .row.cmsg").first.evaluate("e => parseFloat(getComputedStyle(e).paddingTop)")


def test_density_tightens_the_list_and_is_there_from_the_first_paint(page, world):
    dialog = preferences_open(page)
    comfortable = padding_of(page)
    assert page.locator("body").get_attribute("data-density") == "comfortable"
    dialog.get_by_role("button", name="Compact").click()
    expect(page.locator("body")).to_have_attribute("data-density", "compact")
    tight = padding_of(page)
    assert tight < comfortable
    dialog.get_by_role("button", name="Cozy").click()
    expect(page.locator("body")).to_have_attribute("data-density", "cozy")
    assert tight < padding_of(page) < comfortable
    until(page, lambda: file_of(world).get("preferences", {}).get("density") == "cozy", "the file holds the density")
    page.pw.route(re.compile(r"/assets/.*\.js"), lambda route: route.abort() if "theme" not in route.request.url else route.continue_())
    page.reload()                                        # with only theme.js running, the first paint is still cozy
    expect(page.locator("body")).to_have_attribute("data-density", "cozy")


def test_compact_clamps_the_gist_to_a_line_and_hides_the_chip(page, app, world):
    assert app.post("/api/preferences", {"density": "compact"}).status == 200
    opened(page)
    probe = page.locator("#rows .row.cmsg").first.evaluate("""row => {
      const gist = document.createElement('div'), chip = document.createElement('div');
      gist.className = 'gist'; chip.className = 'r4'; row.append(gist, chip);
      return [getComputedStyle(gist).webkitLineClamp, getComputedStyle(chip).display];
    }""")
    assert probe == ["1", "none"]
    clean(page)


def test_high_contrast_changes_every_theme_and_is_kept(page, world):
    dialog = preferences_open(page)
    ink = lambda: page.pw.evaluate("getComputedStyle(document.body).getPropertyValue('--ink').trim().toLowerCase()")
    for theme, plain, strong in (("Day", "#24221e", "#000000"), ("Dusk", "#27211c", "#000000"), ("Night", "#ede7d7", "#ffffff")):
        dialog.get_by_role("button", name=theme).click()
        assert ink() == plain
        dialog.get_by_label("High contrast").check()
        expect(page.locator("body")).to_have_class(re.compile(r"\bhc\b"))
        assert ink() == strong
        dialog.get_by_label("High contrast").uncheck()
        expect(page.locator("body")).not_to_have_class(re.compile(r"\bhc\b"))
    dialog.get_by_label("High contrast").check()
    until(page, lambda: file_of(world).get("preferences", {}).get("high_contrast") is True, "the file holds it")
    page.pw.evaluate("localStorage.clear()")
    page.reload()
    expect(page.locator("body")).to_have_class(re.compile(r"\bhc\b"))
    clean(page)


def test_axe_finds_nothing_on_high_contrast(page, app, world, every_theme):
    from axe_playwright_python.sync_playwright import Axe
    found = lambda: {v["id"]: [n["target"] for n in v["nodes"]] for v in Axe().run(page.pw, options={"iframes": False}).response["violations"]}
    assert app.post("/api/preferences", {"high_contrast": True}).status == 200
    opened(page)
    expect(page.locator("body")).to_have_class(re.compile(r"\bhc\b"))
    assert found() == {}
    clean(page)


def test_the_ai_limit_goes_in_the_file_at_its_top_level_within_its_bounds(page, app, world):
    dialog = ai_open(page, app)
    field = dialog.get_by_label("Daily limit, in US dollars")
    expect(field).to_have_value("15")
    with page.pw.expect_response(lambda r: r.url.endswith("/api/digest") and r.request.method == "GET") as digest:
        field.fill("2.5")
        field.press("Tab")
    assert digest.value.ok                               # what the sync menu says of it comes again
    until(page, lambda: file_of(world).get("ai_daily_limit_usd") == 2.5, "the file holds the limit")
    assert "ai_daily_limit_usd" not in file_of(world).get("preferences", {})
    field.fill("5000")
    field.press("Tab")
    expect(field).to_have_value("1,000")
    until(page, lambda: file_of(world).get("ai_daily_limit_usd") == 1000, "held to its bound")
    clean(page)


def test_the_morning_brief_is_off_until_it_is_ticked_and_then_it_goes_in_the_file(page, app, world):
    dialog = ai_open(page, app)
    held = lambda: file_of(world).get("preferences", {})
    box = dialog.get_by_label("Have today\u2019s brief ready each morning")
    expect(box).not_to_be_checked()
    assert "morning_brief" not in held()
    box.check()
    until(page, lambda: held().get("morning_brief") is True, "the file holds it")
    clean(page)


def test_last_weeks_review_is_off_until_it_is_ticked_and_then_it_goes_in_the_file(page, app, world):
    dialog = ai_open(page, app)
    held = lambda: file_of(world).get("preferences", {})
    box = dialog.get_by_label("Have last week\u2019s review ready each Monday")
    expect(box).not_to_be_checked()
    assert "weekly_review" not in held()
    box.check()
    until(page, lambda: held().get("weekly_review") is True, "the file holds it")
    clean(page)


def test_tidy_by_itself_is_off_until_it_is_ticked_and_then_it_goes_in_the_file(page, app, world):
    dialog = ai_open(page, app)
    held = lambda: file_of(world).get("preferences", {})
    box = dialog.get_by_label("File low-priority mail by itself, once a day")
    expect(box).not_to_be_checked()
    assert "auto_tidy" not in held()
    box.check()
    until(page, lambda: held().get("auto_tidy") is True, "the file holds it")
    clean(page)


def test_notification_choices_and_quiet_hours_go_in_the_file(page, world):
    dialog = preferences_open(page)
    page.get_by_role("tab", name="Notifications").click()
    held = lambda: file_of(world).get("preferences", {})
    expect(dialog.get_by_label("Quiet from")).to_have_count(0)
    dialog.get_by_label("New mail").uncheck()
    dialog.get_by_label("A meeting about to start").uncheck()
    until(page, lambda: held().get("notify_new_mail") is False and held().get("notify_meetings") is False, "the file holds both")
    dialog.get_by_label("Quiet hours").check()
    expect(dialog.get_by_label("Quiet from")).to_have_value("22:00")
    expect(dialog.get_by_label("Quiet until")).to_have_value("07:00")
    dialog.get_by_label("Quiet from").fill("21:30")
    until(page, lambda: held().get("quiet_hours") is True and held().get("quiet_from") == "21:30", "the file holds quiet hours")
    assert "quiet_until" not in held()                   # what nobody changed stays out of the file
    clean(page)


def test_the_export_picker_downloads_the_mail_as_a_zip_in_the_format_chosen(page, world):
    opened(page)
    page.locator("#settingsBtn").click()
    block = page.locator("#exportBlock")
    expect(block.get_by_role("button", name=".eml files")).to_have_attribute("aria-pressed", "true")
    with page.pw.expect_download() as got:
        block.get_by_role("link", name="Export (.zip)").click()
    assert re.fullmatch(r"mailmind-eml-\d{8}T\d{6}Z\.zip", got.value.suggested_filename)
    with zipfile.ZipFile(got.value.path()) as z:
        assert z.namelist() and all(name.endswith(".eml") for name in z.namelist())
    block.get_by_role("button", name="mbox").click()
    with page.pw.expect_download() as got:
        block.get_by_role("link", name="Export (.zip)").click()
    assert re.fullmatch(r"mailmind-mbox-\d{8}T\d{6}Z\.zip", got.value.suggested_filename)
    with zipfile.ZipFile(got.value.path()) as z:
        assert z.namelist() and all(name.endswith(".mbox") for name in z.namelist())
    clean(page)


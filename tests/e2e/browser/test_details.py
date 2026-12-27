"""The small things across the app that no feature's own suite says, each found by an audit: what it says when something fails
or is slow, where a key or a click leaves you, and what the rail, the palette and help name."""
import contextlib
import itertools
import json
import re
import threading
from datetime import timedelta

import pytest
from playwright.sync_api import expect

from fixtures import world as w
from waiting import wait_until

pytestmark = pytest.mark.browser

RECEIPT = "ada-inbox-05-receipt.eml"
READ_ONLY_REFUSED = "Read only is on, so nothing was changed."
MARK_REFUSED = "Couldn’t change a flag — the server refused it"
# The server waits a while for a folder's first read before it answers with what it has, so a list said to be on its first
# read comes no sooner than that.
FIRST_READ = 30_000
_arrivals = itertools.count(1)

# Stands in for the browser's Notification, and lets a test say the tab is in the background.
AWAY = """
window.notes = [];
window.Notification = class { constructor(title, o) { this.title = title; Object.assign(this, o); window.notes.push(this); } close() {} };
window.Notification.permission = "granted";
window.away = false;
Object.defineProperty(document, "hidden", { get: () => window.away });
Object.defineProperty(document, "visibilityState", { get: () => (window.away ? "hidden" : "visible") });
"""

# The page's event stream, where a test can see it: an event published before it is open never reaches the page.
STREAM = "window.EventSource = class extends window.EventSource { constructor(...a) { super(...a); window.stream = this; } };"


def stream_open(page):
    """Waits for the page's event stream (STREAM, added before the page loads) to be open, its server end listening."""
    page.pw.wait_for_function("() => window.stream?.readyState === 1")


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


def curate_drawer(page):
    page.goto(f"/m/{w.ADA}/INBOX")
    page.locator("#statusBtn").click()
    page.get_by_role("button", name=re.compile("^Curate")).click()
    d = page.get_by_role("dialog", name="Curate")
    expect(d).to_be_visible()
    return d


def row(page, world, name):
    assert world.pk(name) is not None, f"{name} has no row in the database"
    return page.locator('#rows .row[data-key="{key}"][data-folder="{folder}"]'.format(**world.copy(name)))


def new_mail(app, world, count, account=w.ADA):
    """`count` messages arrive in the account's inbox and the server's sync of every account finds them, as it does in the
    background: it says new-mail for them, and sync-done for each account. Returns once it has."""
    for _ in range(count):
        n = next(_arrivals)
        world.server.deliver(account, "INBOX", w.variant("ada-inbox-02-lunch-confirm.eml", Message_ID=f"<arrival-{n}@example.test>"))
    assert app.post("/api/refresh", {}).json["ok"]
    app.settle()


def snooze(app, world, *names, minutes):
    """Snoozes each message for `minutes` of the server's clock, as the page's snooze menu does."""
    until = int((app.clock.now + timedelta(minutes=minutes)).timestamp())
    for name in names:
        assert app.snooze(world.copy(name), until=until).status == 200


def wake(app, minutes):
    """The server's clock goes on `minutes`, and its worker wakes what is due: it says snooze-wake for it."""
    app.clock.shift(timedelta(minutes=minutes))
    app.work("snoozes")


@contextlib.contextmanager
def held_elsewhere(app, world, account=w.ADA, folder="Sent"):
    """The account's IMAP gate held on the server until the block ends, as a long mail operation would: a catch-up of
    `folder`, opened over HTTP as a list and let go, whose mail server doesn't answer it. As the block ends that
    connection drops, so that catch-up fails, which nothing here reads."""
    def examining(args):
        return bool(args) and str(args[0]) == folder
    world.server.stall("EXAMINE", user=account, when=examining, times=1)
    opening = threading.Thread(target=app.folder, args=(account, folder), name="opens-another-folder", daemon=True)
    opening.start()
    try:
        assert wait_until(lambda: any(examining(c["args"]) for c in world.server.commands_for(account, "EXAMINE"))), \
            "the long operation never reached the mail server"
        yield
    finally:
        world.server.release_stalls()
        opening.join(60)


@pytest.fixture
def read_only(monkeypatch):
    """The server runs read-only: named before `page`, it is in the environment the server starts with."""
    monkeypatch.setenv("MAILMIND_PROFILE", "read-only")


def test_read_only_refuses_what_it_files_and_the_row_stays(read_only, page, world):
    """Read-only, an archive is refused before anything is queued: nothing waits for a full run, and the row comes back."""
    opened(page)
    expect(page.locator("#statusTxt")).to_have_text("Read-only")
    receipt = row(page, world, RECEIPT)
    receipt.click()
    page.keyboard.press("e")
    expect(page.locator("#toast")).to_have_text(READ_ONLY_REFUSED)
    expect(row(page, world, RECEIPT)).to_have_count(1)
    assert all("status of 409" in p for p in page.problems), page.problems     # the refusal
    page.problems.clear()
    clean(page)


def test_read_only_says_so_in_the_status_menu_and_names_no_switch_the_page_hasnt(read_only, page):
    opened(page)
    page.locator("#statusBtn").click()
    expect(page.get_by_role("dialog", name="Sync status").locator("#readOnlyNote")).to_have_text(
        "Read only is on: MailMind changes nothing on your mail servers, so sending, filing and starring are turned off.")
    clean(page)


def test_read_only_refuses_a_star_says_so_and_the_row_stays_as_it_was(read_only, page, world):
    opened(page)
    receipt = row(page, world, RECEIPT)
    receipt.hover()
    receipt.locator('[data-racts="star"]').click()
    expect(page.locator("#toast")).to_have_text(READ_ONLY_REFUSED)
    receipt.hover()
    expect(receipt.locator('[data-racts="star"]')).to_have_attribute("title", "Star (s)")
    assert "\\Flagged" not in world.where(RECEIPT)["server"][0][3]
    assert all("status of 409" in p for p in page.problems), page.problems     # the refusal
    page.problems.clear()
    clean(page)


def test_a_send_read_only_refuses_comes_back_to_its_composer_and_nothing_waits_to_go(read_only, page, app):
    opened(page)
    page.keyboard.press("c")
    page.get_by_role("combobox", name="To").fill("lin@example.test")
    page.get_by_role("textbox", name="subject").fill("Fabric order")
    page.get_by_role("textbox", name="message body").fill("Hi Lin, the linen came in.")
    page.locator("#cmpSend").click()
    expect(page.locator("#toast")).to_have_text(READ_ONLY_REFUSED)
    expect(page.get_by_role("textbox", name="message body")).to_have_value("Hi Lin, the linen came in.")
    expect(page.get_by_role("textbox", name="subject")).to_have_value("Fabric order")
    expect(page.locator("#sendFloat")).to_have_count(0)
    assert app.get("/api/outbox").json["items"] == []
    assert all("status of 409" in p for p in page.problems), page.problems     # the refusal
    page.problems.clear()
    clean(page)


def test_a_draft_saved_read_only_is_kept_on_this_mac_and_the_tray_says_so(read_only, page):
    opened(page)
    page.keyboard.press("c")
    page.get_by_role("textbox", name="subject").fill("Thread colours")
    page.get_by_role("textbox", name="message body").fill("Which blue did you mean?")
    page.keyboard.press("Escape")                         # closing saves it, here
    page.locator("#outboxBtn").click()
    fly = page.locator("#outboxFly")
    draft = fly.locator(".ob-row", has_text="Thread colours")
    expect(draft).to_contain_text("Kept on this Mac")
    expect(fly).not_to_contain_text("full run")
    clean(page)


def test_opening_unread_mail_read_only_leaves_it_unread_and_asks_no_server(read_only, page, world):
    opened(page)
    receipt = row(page, world, RECEIPT)
    expect(receipt).to_have_class(re.compile(r"\bunread\b"))
    receipt.click()
    expect(page.locator("iframe.rd-iframe").first).to_be_visible()
    page.clock.run_for(3000)                              # well past the moment that marks an opened message read
    page.heard_all_asked()
    expect(receipt).to_have_class(re.compile(r"\bunread\b"))
    assert "\\Seen" not in world.where(RECEIPT)["server"][0][3]
    clean(page)                                           # and no refusal: nothing was asked


DIGEST = re.compile(r"/api/digest$")
CONFIRM = "ada-inbox-02-lunch-confirm.eml"                # unread, and the latest of its conversation: it opens with it
RELOADED = pytest.mark.parametrize("name, conversation", [(RECEIPT, False), (CONFIRM, True)], ids=["a message", "a conversation"])


def reloaded_with_the_digest_held(page, world, name, conversation):
    """`name` opened from its link, as a reload opens it, with the digest's answer held: until it comes, the page can't know
    whether read only is on. Returns what the page says was opened from here, which marks it read (`opened`), and what
    lets the digest come."""
    opened(page)                                          # on Everything, where the row shows
    held, seen = [], page.commands("opened")
    page.pw.route(DIGEST, lambda route: held.append(route))
    account, at = w.ADA.replace("@", "%40"), f"key={world.key(name)}&folder=INBOX&uid={world.uid(name)}"
    page.goto(f"/m/{account}/INBOX?c={world.row(name)['thread_id']}&ca={account}&{at}" if conversation else f"/m/{account}/INBOX?{at}")
    if conversation:
        expect(page.locator(f'#thread .tmsg.open[data-key="{world.key(name)}"]')).to_have_count(1)
    else:
        expect(row(page, world, name)).to_have_class(re.compile(r"\bunread\b"))
    expect(page.locator("iframe.rd-iframe").first).to_be_visible()
    expect(page.locator("#statusTxt")).to_have_text("Connecting…")

    def release():
        assert held, "the page never asked for the digest"
        page.pw.unroute(DIGEST)
        with page.pw.expect_response(DIGEST):
            for route in held:
                route.continue_()
        expect(page.locator("#statusTxt")).not_to_have_text("Connecting…")
    return seen, release


@RELOADED
def test_reloaded_open_mail_is_marked_read_once_the_digest_says_read_only_is_off(page, world, name, conversation):
    seen, release = reloaded_with_the_digest_held(page, world, name, conversation)
    page.clock.run_for(3000)                              # well past the moment that marks an opened message read
    page.heard_all_asked()
    assert seen == []                                     # whether read only is on isn't known yet
    release()
    page.clock.run_for(1500)
    until(page, lambda: "\\Seen" in world.where(name)["server"][0][3], "the open message was never marked read")
    page.heard_all_asked()
    assert [told["rows"] for told in seen] == [[{"copy": world.copy(name)}]]     # the message, alone
    clean(page)


@RELOADED
def test_reloaded_open_mail_read_only_asks_no_server_to_mark_it_read_before_the_digest_comes_or_after(
        read_only, page, world, name, conversation):
    seen, release = reloaded_with_the_digest_held(page, world, name, conversation)
    page.clock.run_for(3000)
    page.heard_all_asked()
    assert seen == []
    release()
    expect(page.locator("#statusTxt")).to_have_text("Read-only")
    page.clock.run_for(3000)
    page.heard_all_asked()
    assert seen == []
    assert "\\Seen" not in world.where(name)["server"][0][3]
    clean(page)                                           # and no refusal: nothing was asked


def test_a_rows_snooze_button_asks_when_and_snoozes_that_row(page, world):
    opened(page)
    receipt = row(page, world, RECEIPT)
    receipt.hover()
    receipt.locator('[data-racts="snooze"]').click()
    menu = page.get_by_role("dialog", name="Snooze until")
    expect(menu).to_be_visible()
    expect(receipt).not_to_have_class(re.compile(r"\bsel\b"))   # asking about a row doesn't open it
    menu.get_by_role("button", name=re.compile("Tomorrow")).click()
    expect(receipt).to_have_count(0)
    expect(page.locator("#toast")).to_have_text("Snoozed")
    clean(page)


def test_a_rows_star_and_read_buttons_change_that_row_where_it_stands(page, world):
    opened(page)
    receipt = row(page, world, RECEIPT)
    receipt.hover()
    star = receipt.locator('[data-racts="star"]')
    expect(star).to_have_attribute("title", "Star (s)")
    star.click()
    expect(page.locator("#toast")).to_have_text("Starred")
    until(page, lambda: "\\Flagged" in world.where(RECEIPT)["server"][0][3], "the star never reached the server")
    receipt.hover()
    expect(star).to_have_attribute("title", "Unstar (s)")
    star.click()
    expect(page.locator("#toast")).to_have_text("Unstarred")
    until(page, lambda: "\\Flagged" not in world.where(RECEIPT)["server"][0][3], "the unstar never reached the server")
    seen = receipt.locator('[data-racts="seen"]')
    receipt.hover()
    expect(seen).to_have_attribute("title", "Mark read")
    seen.click()
    expect(page.locator("#toast")).to_have_text("Marked read")
    expect(receipt).not_to_have_class(re.compile(r"\bunread\b"))
    until(page, lambda: "\\Seen" in world.where(RECEIPT)["server"][0][3], "the read mark never reached the server")
    receipt.hover()
    expect(seen).to_have_attribute("title", "Mark unread (u)")
    seen.click()
    expect(page.locator("#toast")).to_have_text("Marked unread")
    expect(receipt).to_have_class(re.compile(r"\bunread\b"))
    until(page, lambda: "\\Seen" not in world.where(RECEIPT)["server"][0][3], "the unread mark never reached the server")
    expect(page.locator("iframe.rd-iframe")).to_have_count(0)    # none of that opened it
    clean(page)


def test_a_conversations_read_button_marks_every_member_it_is_unread_for(page, world):
    opened(page)
    lunch = page.locator("#rows .row[data-key]").filter(has=page.locator(".thr-count")).filter(has_text="unch").first
    lunch.hover()
    expect(lunch.locator('[data-racts="seen"]')).to_have_attribute("title", "Mark conversation read")
    lunch.locator('[data-racts="seen"]').click()
    expect(page.locator("#toast")).to_have_text("Marked read")
    expect(lunch).not_to_have_class(re.compile(r"\bunread\b"))
    both = ("ada-inbox-01-lunch.eml", "ada-inbox-02-lunch-confirm.eml")
    until(page, lambda: all("\\Seen" in world.where(n)["server"][0][3] for n in both), "a member stayed unread on the server")
    clean(page)


def test_a_double_click_on_a_row_reads_it_in_focus(page, world):
    opened(page)
    receipt = row(page, world, RECEIPT)
    receipt.locator(".sj").dblclick()
    expect(receipt).to_have_class(re.compile(r"\bsel\b"))
    expect(page.locator("body")).to_have_class(re.compile("read-focus"))
    clean(page)


def test_asking_for_the_folders_leaves_focus_reading_and_focus_reading_closes_their_drawer(page, world):
    page.set_viewport_size({"width": 1000, "height": 800})      # the rail is a drawer here, and focus reading still is one
    opened(page)
    row(page, world, RECEIPT).click()
    body = page.locator("body")
    page.keyboard.press("Enter")
    expect(body).to_have_class(re.compile("read-focus"))
    page.keyboard.press("[")
    expect(body).not_to_have_class(re.compile("read-focus"))
    expect(body).to_have_class(re.compile("rail-open"))
    page.keyboard.press("Enter")
    expect(body).to_have_class(re.compile("read-focus"))
    expect(body).not_to_have_class(re.compile("rail-open"))
    clean(page)


def test_changing_from_swaps_the_signature_and_leaves_one_you_edited(page, app, world):
    for who, signature in ((w.ADA, "Ada at Quilt"), (w.BEA, "Bea at Quilt")):
        assert app.post("/api/accounts/edit", {"email": who, "signature": signature}).json["ok"]
    opened(page)
    page.keyboard.press("c")
    text = page.get_by_role("textbox", name="message body")
    expect(text).to_have_value("\n\n-- \nAda at Quilt")
    text.focus()
    page.pw.evaluate("document.querySelector('#cmpBody').setSelectionRange(0, 0)")
    page.keyboard.type("Hello")
    page.locator("#cmpFrom").select_option(w.BEA)
    expect(text).to_have_value("Hello\n\n-- \nBea at Quilt")
    until(page, lambda: page.pw.evaluate("document.querySelector('#cmpBody').selectionStart") == 5, "you go on writing where you were")
    text.fill("Hello\n\n-- \nBea, edited")
    page.locator("#cmpFrom").select_option(w.ADA)
    expect(text).to_have_value("Hello\n\n-- \nBea, edited")    # yours now: it stays
    clean(page)


def test_new_mail_in_the_background_notifies_and_counts_in_the_title_and_here_it_is_said(page, app, world):
    page.pw.add_init_script(AWAY + STREAM)
    opened(page)
    stream_open(page)
    page.pw.evaluate("window.away = true")
    new_mail(app, world, 2)
    expect(page.pw).to_have_title("(2) MailMind")
    new_mail(app, world, 1)
    expect(page.pw).to_have_title("(3) MailMind")
    first = page.pw.evaluate("({ title: notes[0].title, body: notes[0].body, tag: notes[0].tag })")
    assert first == {"title": "New mail · Ada", "body": "2 new messages", "tag": f"mailmind-{w.ADA}"}
    page.pw.evaluate("window.away = false; document.dispatchEvent(new Event('visibilitychange'))")
    expect(page.pw).to_have_title("MailMind")
    new_mail(app, world, 1)
    expect(page.locator("#srLive")).to_have_text("1 new message arrived in Ada")
    assert page.pw.evaluate("notes.length") == 2               # with someone here, no desktop notification
    clean(page)


@pytest.mark.parametrize("preferences, notes", [
    ({"notify_new_mail": False}, 0),
    ({"quiet_hours": True, "quiet_from": "11:00", "quiet_until": "13:00"}, 0),
    ({"quiet_hours": True, "quiet_from": "13:00", "quiet_until": "14:00"}, 1),
    ({"notify_meetings": False}, 1),
], ids=["turned off", "in quiet hours", "outside them", "the other kind off"])
def test_new_mail_notifies_as_the_preferences_say_and_the_title_counts_it_anyway(page, app, world, preferences, notes):
    assert app.post("/api/preferences", preferences).status == 200
    page.pw.add_init_script(AWAY + STREAM)
    opened(page)
    stream_open(page)
    page.pw.evaluate("window.away = true")
    new_mail(app, world, 2)
    expect(page.pw).to_have_title("(2) MailMind")
    assert page.pw.evaluate("notes.length") == notes
    clean(page)


def test_filing_the_server_refuses_after_its_answer_says_so_and_lists_the_message_again(page, world):
    # Answered once accepted, the reader went on; the server's no comes after, and the message is back in the list.
    opened(page)
    receipt = row(page, world, RECEIPT)
    receipt.click()
    expect(receipt).to_have_class(re.compile(r"\bsel\b"))
    world.server.fail("UID MOVE", user=w.ADA, times=None)
    world.server.fail("UID COPY", user=w.ADA, times=None)
    page.keyboard.press("e")
    expect(page.locator("#toast")).to_have_text("Couldn’t archive — the server refused it")
    expect(receipt).to_be_visible()
    clean(page)


def test_a_star_says_so_either_way(page, world):
    opened(page)
    row(page, world, RECEIPT).click()
    page.keyboard.press("s")
    expect(page.locator("#toast")).to_have_text("Starred")
    page.keyboard.press("s")
    expect(page.locator("#toast")).to_have_text("Unstarred")
    clean(page)


@pytest.mark.parametrize("mark, was", [("star", "Star (s)"), ("seen", "Mark read"), ("seen", "Mark unread (u)")],
                         ids=["starred", "read", "unread"])
def test_a_mark_the_server_refuses_after_its_answer_says_so_and_comes_off_the_row(page, app, world, mark, was):
    if was == "Mark unread (u)":                            # so it is read to begin with
        assert app.flag("seen", world.copy(RECEIPT)).status == 200
        app.settle()
    opened(page)
    receipt = row(page, world, RECEIPT)
    button = receipt.locator(f'[data-racts="{mark}"]')
    expect(button).to_have_attribute("title", was)
    world.server.fail("UID STORE", user=w.ADA, times=None)
    receipt.hover()
    button.click()
    expect(page.locator("#toast")).to_have_text(MARK_REFUSED)
    expect(button).to_have_attribute("title", was)
    clean(page)


@pytest.mark.parametrize("button, refusal", [
    ("Archive (e)", "Couldn’t archive — the server refused it"), ("Star (s)", MARK_REFUSED),
], ids=["filed", "starred"])
def test_a_refusal_heard_before_the_answer_is_said_last_and_the_row_is_as_it_was(page, world, button, refusal):
    """The answer says the change is accepted, and its server's refusal comes on the event stream: either may reach the
    page first."""
    opened(page)
    receipt = row(page, world, RECEIPT)
    for command in ("UID MOVE", "UID COPY", "UID STORE"):
        world.server.fail(command, user=w.ADA, times=None)
    held = []
    page.pw.route("**/api/command", lambda route: held.append(route))
    receipt.hover()
    receipt.locator(f'.ract[title="{button}"]').click()
    until(page, lambda: held, "the page never sent the command")
    with page.pw.expect_request("**/api/pending"):          # the tray, read again: the page has heard the refusal
        answer = held[0].fetch(headers={**held[0].request.headers, "sec-fetch-site": "same-origin"})
    held[0].fulfill(response=answer)
    expect(receipt).to_be_visible()
    expect(receipt.locator('[data-racts="star"]')).to_have_attribute("title", "Star (s)")
    expect(page.locator("#toast")).to_have_text(refusal)
    clean(page)


def test_with_single_keys_off_help_still_opens(page, app, world):
    assert app.post("/api/preferences", {"single_keys": False}).status == 200
    opened(page)
    receipt = row(page, world, RECEIPT)
    receipt.click()
    page.keyboard.press("e")
    page.keyboard.press("?")
    expect(page.locator(".legsearch")).to_contain_text("from:")
    expect(receipt).to_have_count(1)                            # off, as you asked: the key before ? was heard first
    clean(page)


def test_help_names_the_search_operators(page, world):
    opened(page)
    page.keyboard.press("?")
    expect(page.locator(".legsearch")).to_contain_text("-exclude")
    clean(page)


def test_the_account_menu_names_itself_marks_yours_says_who_cant_connect_and_leads_to_settings(page, app, world):
    digest = app.get("/api/digest").json
    digest["status"] = {**digest["status"], w.BEA: {"health": "error"}}
    page.pw.route(re.compile(r"/api/digest"), lambda route: route.fulfill(json=digest))
    opened(page)
    switch = page.locator("#acctSw")
    expect(switch).to_have_attribute("title", "Ada — switch account")
    expect(switch.locator(".as-chev")).to_have_count(1)
    switch.click()
    expect(page.locator(".am-ttl")).to_have_text("Show mail from")
    menu = page.locator(".acct-menu")
    expect(menu.locator(".am-item", has_text="Ada").locator(".am-chk")).to_have_count(1)
    expect(menu.locator(".am-item", has_text="Bea").locator(".err")).to_have_text("can’t connect")
    menu.get_by_role("menuitemradio", name=re.compile("^All inboxes")).click()
    expect(switch.locator("small.err")).to_have_text(re.compile(r"^1 of \d can’t connect$"))
    switch.click()
    page.locator(".acct-menu .am-item", has_text="Add or manage accounts").click()
    expect(page.get_by_role("heading", name="Settings", exact=True)).to_be_visible()
    clean(page)


def test_a_line_sets_managing_accounts_apart_from_the_accounts(page, world):
    opened(page)
    page.locator("#acctSw").click()
    line = page.locator('.acct-menu [role="separator"]')
    expect(line).to_be_visible()
    assert line.evaluate("e => [getComputedStyle(e).borderTopStyle, parseFloat(getComputedStyle(e).borderTopWidth) > 0]") == ["solid", True]
    clean(page)


def test_the_rail_keeps_its_order_and_all_inboxes_is_one_inbox(page, world):
    opened(page)
    names = page.locator("#folderrail .frow .fn")
    expect(names.last).to_have_text("Snoozed")
    labels = names.all_inner_texts()
    assert labels[0] == "Inbox" and labels.index("Feed") < labels.index("Snoozed")
    assert labels.index("Feed") > labels.index("Sent")           # folders, then views, then what isn't a folder
    page.locator("#acctSw").click()
    page.get_by_role("menuitemradio", name=re.compile("^All inboxes")).click()
    expect(page.locator("#listTitle")).to_have_text("Inbox")
    expect(page.locator("#folderrail .frow.on .fn")).to_have_text("Inbox")
    expect(page.locator("#folderrail")).not_to_contain_text("newest first")
    clean(page)


def test_the_rail_folded_to_icons_tells_its_built_in_views_apart(page, world):
    opened(page)
    icons = page.locator('#folderrail [data-view^="__"] use').evaluate_all("us => us.map((u) => u.getAttribute('href'))")
    assert len(icons) > 5 and len(set(icons)) == len(icons), icons
    assert page.evaluate("ids => ids.filter((id) => !document.querySelector(id))", icons) == [], "each is on the sheet"
    clean(page)


def test_the_inboxs_tabs_stand_with_no_count_under_their_line(page, world):
    opened(page)
    line = page.locator("#lhTabs").bounding_box()
    head = page.locator(".listhead").bounding_box()
    assert head["y"] + head["height"] - (line["y"] + line["height"]) < 3, "nothing under the tabs but the head's own edge"
    page.locator("#folderrail .frow", has_text="Sent").click()
    expect(page.locator("#count")).to_have_text(re.compile(r"^\d+ "))      # a folder with no tabs says how many it holds
    expect(page.locator("#count")).to_be_in_viewport()
    assert page.locator("#count").bounding_box()["width"] > 20
    clean(page)


def test_a_rows_buttons_leave_its_subject_whole(page, world):
    opened(page)
    row = page.locator("#rows .row").first
    row.hover()
    buttons, subject = row.locator(".racts").bounding_box(), row.locator(".r2sub").bounding_box()
    assert buttons["y"] + buttons["height"] <= subject["y"]
    clean(page)


def test_a_saved_view_doesnt_offer_to_be_saved_again(page, world):
    opened(page)
    asked = []
    page.pw.on("dialog", lambda d: (asked.append(d.message), d.dismiss()))
    page.locator('#folderrail [data-view]:not([data-view^="__lane_"])').first.click()
    expect(page.locator("#clientCtx")).to_be_visible()
    expect(page.locator("#clientCtx .ctx-save")).to_have_count(0)
    page.keyboard.press("v")
    assert asked == []                                          # a prompt holds the key until it is answered
    page.locator("#search").fill("is:unread from:lin")
    page.keyboard.press("Enter")
    expect(page.locator("#clientCtx .ctx-save")).to_be_visible()
    clean(page)


def test_a_click_anywhere_on_a_flooding_sender_opens_its_cleanup(page, world):
    for i in range(2):
        world.deliver(w.ADA, "INBOX", w.variant("ada-inbox-03-newsletter.eml", Message_ID=f"<issue-{300 + i}@loom.example.test>", Subject=f"Issue {300 + i}"))
    d = curate_drawer(page)
    d.locator(".flood-row .flood-nm").first.click()
    expect(page.get_by_role("dialog", name="Clean up a sender")).to_be_visible()
    clean(page)


def test_an_audit_line_opens_its_account(page, world):
    page.pw.route(re.compile(r"/api/audit"), lambda route: route.fulfill(json={"ok": True, "events": [
        {"ts": "2026-11-02T11:00:00+00:00", "kind": "reconcile", "account": "gone@example.test", "pruned": 1},
        {"ts": "2026-11-02T10:00:00+00:00", "kind": "reconcile", "account": w.BEA, "pruned": 2}]}))
    d = curate_drawer(page)
    page.locator('#console .ln[data-acct="gone@example.test"]').click()    # a removed account has no folders to open
    expect(d).to_be_visible()
    page.locator(f'#console .ln[data-acct="{w.BEA}"]').click()
    expect(d).to_have_count(0)
    expect(page.locator("#acctSw")).to_contain_text(w.BEA)
    clean(page)


def test_aborting_a_sweep_says_so_and_escape_aborts_it(page, world):
    world.deliver(w.ADA, "INBOX", w.raw("ada-inbox-12-scam.eml"))
    d = curate_drawer(page)
    sweep = d.get_by_role("button", name=re.compile(r"^Sweep \d+")).first
    sweep.click()
    d.get_by_role("button", name="Abort").click()
    expect(page.locator("#toast")).to_have_text("Aborted")
    expect(d.locator(".armline")).to_have_count(0)
    sweep.click()
    expect(d.locator(".armline")).to_be_visible()
    page.keyboard.press("Escape")
    expect(d.locator(".armline")).to_have_count(0)
    expect(d).to_be_visible()                                   # the sweep, not the drawer
    clean(page)


def test_escape_in_settings_steps_back_one_thing_at_a_time(page, world):
    opened(page)
    page.locator("#settingsBtn").click()
    title = page.get_by_role("heading", name="Settings", exact=True)
    expect(title).to_be_visible()
    page.locator("#setAdd").click()
    field = page.locator("#setList input").first
    field.focus()
    page.keyboard.press("Escape")                               # out of the field, with what's typed still there
    expect(field).not_to_be_focused()
    expect(field).to_be_visible()
    page.keyboard.press("Escape")                               # out of the form
    expect(page.locator("#setAdd")).to_be_visible()
    expect(page.locator("#setList input")).to_have_count(0)
    expect(title).to_be_visible()
    remove = page.locator("#setList .set-mini.danger").first
    page.hold()                                                 # it stops asking by itself after 3 s of the page's clock
    remove.click()
    expect(remove).to_have_text("Confirm?")
    page.keyboard.press("Escape")                               # out of asking
    expect(remove).to_have_text("Remove")
    page.clock.resume()
    expect(title).to_be_visible()
    page.keyboard.press(",")
    expect(title).to_be_hidden()
    page.locator("#settingsBtn").click()
    expect(title).to_be_visible()
    page.keyboard.press("Escape")
    expect(title).to_be_hidden()
    clean(page)


def test_a_message_slow_to_come_shows_what_is_known_and_says_so(page, world):
    opened(page)
    page.pw.route(re.compile(r"/api/message/body"), lambda route: None)    # no answer yet
    receipt = row(page, world, RECEIPT)
    receipt.click()
    expect(page.locator("#reader .rd-subj")).to_have_text(receipt.locator(".sj").inner_text())
    expect(page.locator("#rdSkelHint")).to_contain_text("Still fetching from the server", timeout=7000)
    clean(page)


def test_a_message_that_wont_load_offers_retry(page, world):
    opened(page)
    page.pw.route(re.compile(r"/api/message/body"), lambda route: route.fulfill(status=500, body="{}"))
    row(page, world, RECEIPT).click()
    expect(page.locator("#reader .nores")).to_contain_text("Couldn’t load.", timeout=7000)
    page.pw.unroute(re.compile(r"/api/message/body"))
    page.locator("#reader").get_by_role("button", name="Retry").click()
    expect(page.locator("#reader .rd-frame, #reader iframe").first).to_be_visible()
    page.problems[:] = [p for p in page.problems if "500" not in p]
    clean(page)


def test_the_palette_says_what_each_command_does(page, app, world):
    assert app.post("/api/preferences", {"ai_enabled": True}).status == 200     # AI mode on: the weekly review is offered
    opened(page)
    page.keyboard.press("ControlOrMeta+k")
    labels = page.locator("#plist .pi-l").all_inner_texts()
    for label in ("Compose new message", "Commitments — your to-dos", "Weekly review — how your week went", "Feed (lane)"):
        assert label in labels
    assert "Views" in page.locator("#plist .pgrp").all_inner_texts()
    page.keyboard.press("Escape")
    row(page, world, RECEIPT).click()
    page.keyboard.press("ControlOrMeta+k")
    page.locator("#pq").fill("Reading settings")
    expect(page.locator(".pi.sel")).to_have_text("Reading settings — width, text, mail colors")
    page.keyboard.press("Enter")
    expect(page.locator(".read-menu")).to_be_visible()
    clean(page)


def test_the_palette_reaches_every_accounts_folders(page, world):
    opened(page)
    page.keyboard.press("ControlOrMeta+k")
    page.locator("#pq").fill("Cy / All mail")
    expect(page.locator(".pi.sel")).to_contain_text("Cy / All mail")
    page.keyboard.press("Enter")
    expect(page.locator("#listTitle")).to_have_text("All mail")
    expect(page.locator("#acctSw")).to_contain_text("Cy")
    clean(page)


def test_the_theme_button_says_which_theme(page, world):
    opened(page)
    page.locator("#themeBtn").click()
    expect(page.locator("#toast")).to_have_text(re.compile(r"^(Day|Dusk|Night) theme$"))
    clean(page)


def test_the_slash_key_opens_the_folded_search_on_a_phone_and_an_empty_one_folds_back(page, world):
    page.set_viewport_size({"width": 420, "height": 800})
    opened(page)
    page.keyboard.press("/")
    body = page.locator("body")
    expect(body).to_have_class(re.compile("search-open"))
    expect(page.locator("#search")).to_be_focused()
    page.locator("#search").blur()
    expect(body).not_to_have_class(re.compile("search-open"))
    clean(page)


def test_a_folder_on_a_desktop_opens_on_its_first_message_and_closing_it_stays_closed(page, world):
    opened(page)
    expect(page.locator("#reader .rd-subj")).to_have_count(0)    # the Inbox opens on the brief
    page.locator('#folderrail [data-folder="Archive"]').click()
    first = page.locator("#rows .row[data-key]").first
    expect(first).to_have_class(re.compile(r"\bsel\b"))
    expect(page.locator("#reader .rd-subj")).to_be_visible()
    page.keyboard.press("Escape")
    expect(first).not_to_have_class(re.compile(r"\bsel\b"))
    expect(page.locator("#reader")).to_have_text("No message selected.")
    page.wait_for_timeout(100)      # a list read again just after would open it again; nothing on the page says one came back
    expect(first).not_to_have_class(re.compile(r"\bsel\b"))
    clean(page)


def test_reconcile_says_how_many_stand(page, world):
    opened(page)
    with world.server.lock:                                      # deleted in another client
        world.server.mailbox(w.ADA, "INBOX").messages.pop(world.uid(RECEIPT))
    page.keyboard.press("ControlOrMeta+k")
    page.locator("#pq").fill("Reconcile")
    page.keyboard.press("Enter")
    expect(page.locator("#toast")).to_have_text(re.compile(r"^Struck 1 deleted items · [\d,]+ stand$"), timeout=7000)
    clean(page)


def test_a_meeting_about_to_start_notifies_with_where_and_a_click_opens_the_invite(page, world):
    key = world.key(RECEIPT)
    page.pw.add_init_script(AWAY + "window.away = true;")
    page.pw.route("**/api/upcoming", lambda route: route.fulfill(json={"ok": True, "items": [
        {"key": key, "folder": "INBOX", "uid": world.uid(RECEIPT), "account": w.ADA, "start": "2026-11-02T12:05:00+00:00", "end": "2026-11-02T12:35:00+00:00", "summary": "Standup", "location": "Room 1", "organizer": "", "all_day": False}]}))
    opened(page)
    expect(page.locator("#soonPill")).to_be_visible()
    until(page, lambda: page.pw.evaluate("notes.filter((n) => n.tag.startsWith('mailmind-soon-')).length") == 1, "the reminder went out")
    note = page.pw.evaluate("(() => { const n = notes.find((x) => x.tag.startsWith('mailmind-soon-')); return { title: n.title, body: n.body }; })()")
    assert note["title"] == "Standup starts in 5 min"
    assert note["body"].endswith(" · Room 1")
    page.pw.evaluate("notes.find((x) => x.tag.startsWith('mailmind-soon-')).onclick()")
    expect(row(page, world, RECEIPT)).to_have_class(re.compile(r"\bsel\b"))
    clean(page)


def test_a_meeting_about_to_start_stays_on_the_pill_when_its_notification_is_turned_off(page, app, world):
    assert app.post("/api/preferences", {"notify_meetings": False}).status == 200
    page.pw.add_init_script(AWAY + "window.away = true;")
    page.pw.route("**/api/upcoming", lambda route: route.fulfill(json={"ok": True, "items": [
        {"key": world.key(RECEIPT), "folder": "INBOX", "uid": world.uid(RECEIPT), "account": w.ADA, "start": "2026-11-02T12:05:00+00:00", "end": "2026-11-02T12:35:00+00:00", "summary": "Standup", "location": "Room 1", "organizer": "", "all_day": False}]}))
    opened(page)
    expect(page.locator("#soonPill")).to_be_visible()
    expect(page.locator("#srLive")).to_have_text("Standup starts in 5 min")
    assert page.pw.evaluate("notes.filter((n) => n.tag.startsWith('mailmind-soon-')).length") == 0
    clean(page)


def test_mail_back_from_snooze_says_so_where_no_list_shows_it(page, app, world):
    snooze(app, world, RECEIPT, minutes=10)
    snooze(app, world, "ada-inbox-03-newsletter.eml", "ada-inbox-09-rfc2047-folded.eml", minutes=20)
    page.pw.add_init_script(STREAM)
    opened(page)
    stream_open(page)
    with page.pw.expect_request("**/api/view/hear"):      # the list hears it from its view: the event was heard here
        wake(app, minutes=11)
    expect(page.locator("#newPill")).to_have_count(0)     # it's on the list you're looking at
    page.locator("#search").fill("from:lin")
    page.keyboard.press("Enter")
    expect(page.locator("#clientCtx")).to_be_visible()
    wake(app, minutes=10)
    pill = page.locator("#newPill")
    expect(pill).to_contain_text("2 back from snooze")
    page.pw.clock.run_for(10_000)                          # no toast's life: it stays said until it's looked at
    expect(pill).to_contain_text("2 back from snooze")
    pill.click()
    page.expect_where(r"/INBOX")
    expect(pill).to_have_count(0)
    clean(page)


def test_mail_back_from_snooze_is_said_over_another_folder_of_its_account(page, app, world):
    snooze(app, world, RECEIPT, minutes=10)
    page.pw.add_init_script(STREAM)
    opened(page)
    stream_open(page)
    page.locator('.frow[data-folder="Sent"]').first.click()
    page.expect_where(r"/Sent")
    wake(app, minutes=11)
    expect(page.locator("#newPill")).to_contain_text("1 back from snooze")
    clean(page)


def test_new_mail_and_mail_back_from_snooze_share_the_pill(page, app, world):
    snooze(app, world, RECEIPT, minutes=10)
    page.pw.add_init_script(STREAM)
    opened(page)
    stream_open(page)
    page.locator('.frow[data-folder="Sent"]').first.click()
    page.expect_where(r"/Sent")
    wake(app, minutes=11)
    new_mail(app, world, 3)
    expect(page.locator("#newPill")).to_contain_text("3 new, 1 back from snooze")
    clean(page)


def test_a_week_with_nothing_unanswered_says_so(page, world, ai):
    page.goto("/")
    page.get_by_role("button", name="Your week").click()
    panel = page.get_by_role("dialog", name="Weekly review")
    expect(panel.locator(".rv-empty")).to_have_text("Nothing important is unanswered.")
    expect(panel.locator(".rv-sec", has_text="Still needs you")).to_have_text("Still needs you")
    clean(page)


def test_a_review_that_cant_be_written_says_why(page, world, ai):
    refused = {"type": "/problems/unreadable", "title": "Unreadable", "status": 422, "detail": "The mail couldn't be read"}
    page.pw.route("**/api/review", lambda route: route.fulfill(status=422, content_type="application/problem+json", body=json.dumps(refused)))
    page.goto("/")
    page.get_by_role("button", name="Your week").click()
    panel = page.get_by_role("dialog", name="Weekly review")
    expect(panel.locator(".rv-err")).to_contain_text("The mail couldn't be read")
    page.problems[:] = [p for p in page.problems if "422" not in p]
    clean(page)


def test_search_scope_narrows_to_this_account_and_is_remembered(page, world, ai):
    opened(page)
    page.locator("#search").fill("in:INBOX")
    page.keyboard.press("Enter")
    toggle = page.locator("#scopeTog")
    expect(toggle).to_have_text("all accounts ▾")
    expect(page.locator("#rows .acctchip", has_text="Bea").first).to_be_visible()
    toggle.click()
    expect(toggle).to_have_text("this account ▾")
    expect(page.locator("#rows .acctchip", has_text="Bea")).to_have_count(0)
    expect(page.locator("#rows .row").first).to_be_visible()
    page.pw.reload()
    expect(page.locator("#scopeTog")).to_have_text("this account ▾")
    with page.pw.expect_request("**/api/ai/ask") as asked:
        page.locator("#search").fill("? when is lunch")
        page.keyboard.press("Enter")
    assert asked.value.post_data_json["account"] == w.ADA
    clean(page)

def test_closing_a_bulk_action_takes_the_command_out_of_the_search_box(page, world, ai):
    opened(page)
    box = page.get_by_role("combobox", name="Search")
    page.keyboard.press("/")
    box.fill("!")
    box.press("Enter")
    expect(page.locator(".do-intro")).to_contain_text("before anything happens")
    page.get_by_role("button", name="Close").click()
    expect(page.locator(".do-intro")).to_have_count(0)
    expect(box).to_have_value("")
    clean(page)

def test_with_the_event_stream_down_the_counts_and_the_tray_are_still_read(page, app, world):
    page.route("**/api/events", lambda route: route.abort())
    asked = []
    page.on("request", lambda r: asked.append(r.url))
    opened(page)
    page.heard_all_asked()                                      # what opening the page asked for, before the timers
    asked.clear()
    page.clock.run_for(21_000)
    until(page, lambda: any("/api/outbox" in u for u in asked), "the tray was never read again")
    assert not any("/api/digest" in u for u in asked)
    page.clock.run_for(25_000)
    until(page, lambda: any("/api/digest" in u for u in asked), "the counts were never read again")
    assert all("/api/events" in p or "ERR_FAILED" in p for p in page.problems), page.problems
    page.problems.clear()
    assert page.blocked == [], page.blocked


def test_with_the_event_stream_up_nothing_is_read_on_a_timer(page, app, world):
    asked = []
    page.pw.add_init_script(STREAM)
    opened(page)
    expect(page.get_by_role("option").first).to_be_visible()
    stream_open(page)
    page.on("request", lambda r: asked.append(r.url))
    page.clock.run_for(46_000)                                  # each timer's read is asked for as it goes off
    page.heard_all_asked()
    assert not any("/api/digest" in u or "/api/outbox" in u for u in asked), asked
    clean(page)

def test_settings_says_what_each_inbox_holds_and_what_stops_one_answering(page, app, world):
    stats = app.get("/api/stats").json
    held = {a["account"]: a["in_inbox"] for a in stats["accounts"]}
    down = dict(stats, accounts=[dict(a, error="LoginFailedForGood and more", in_inbox=None) if a["account"] == w.BEA else a
                                 for a in stats["accounts"]])
    page.route("**/api/stats", lambda route: route.fulfill(json=down))
    opened(page)
    page.locator("#settingsBtn").click()
    ada = page.locator(f'.set-row[data-email="{w.ADA}"]')
    expect(ada.locator(".acts .set-count")).to_have_text(f"{held[w.ADA]} in the Inbox")
    bea = page.locator(f'.set-row[data-email="{w.BEA}"]')
    expect(bea.locator(".acts .set-count")).to_have_text("Can’t connect")
    expect(bea.locator(".chip-dot")).to_have_class(re.compile(r"\berror\b"))
    expect(ada.locator(".chip-dot")).not_to_have_class(re.compile(r"\berror\b"))
    clean(page)

def test_a_view_that_wont_go_says_so(page, app, world):
    opened(page)
    page.pw.on("dialog", lambda d: d.accept("Lunch"))
    page.keyboard.press("/")
    box = page.get_by_role("combobox", name="Search")
    box.fill("from:lin")
    box.press("Enter")
    page.locator("#clientCtx .ctx-save").click()
    view = page.locator("#folderrail [data-view]", has_text="Lunch")
    expect(view).to_be_visible()
    page.route("**/api/views", lambda route: route.abort() if route.request.method == "POST" else route.fallback())
    page.locator("#folderrail .vrow", has_text="Lunch").locator(".vdel").dispatch_event("click")   # at this width the rail folds it away
    expect(page.locator("#toast")).to_have_text("Couldn\u2019t remove view")
    assert all("ERR_FAILED" in p for p in page.problems), page.problems
    page.problems.clear()
    assert page.blocked == [], page.blocked

def test_a_card_on_the_brief_says_where_it_filed_the_mail(page, app, world, ai):
    from fakes import anthropic_api as fa
    import stored as store
    lunch, receipt = "ada-inbox-01-lunch.eml", RECEIPT
    with app.stopped():                                         # triaged, so the brief has cards
        c = store.conn()
        try:
            for name in (lunch, receipt):
                store.save_summary(c, world.pk(name), "A summary.", 5, "action-needed", "Reply", "claude-opus-5-5", "2026-11-02T11:00:00+00:00")
            c.commit()
        finally:
            c.close()
    ai.responder = lambda req: (fa.answer({"narrative": "Lin is waiting.", "groups": []})
                                if "narrative" in ((req.schema or {}).get("properties") or {}) else None)
    page.goto("/")
    page.locator(f'.bf-need[data-key="{world.key(receipt)}"]').get_by_role("button", name=re.compile("^Archive")).click()
    expect(page.locator("#toast")).to_have_text("Archived \u00b7 in the mailbox's Archive")
    expect(page.locator("#undoFloat")).to_contain_text("Archived")
    page.locator(f'.bf-need[data-key="{world.key(lunch)}"]').get_by_role("button", name=re.compile("^Delete")).click()
    expect(page.locator("#toast")).to_have_text("Deleted \u00b7 in the mailbox's Trash")
    expect(page.locator("#undoFloat")).to_contain_text("Deleted")
    clean(page)

def test_a_folder_opened_again_shows_what_its_catch_up_brings(page, app, world):
    page.goto(f"/m/{w.ADA}/INBOX")
    folder = lambda name: page.locator("#folderrail .frow", has_text=re.compile(f"^{name}"))
    rows = page.locator("#rows .row[data-key]")
    expect(page.locator("#listTitle")).to_have_text("Inbox")
    world.server.deliver(w.ADA, "Archive", w.variant("ada-inbox-03-newsletter.eml", Message_ID="<issue-219@example.test>"))
    # Archive was read as the world was made, and not since by this server, so opening it is due a catch-up.
    with held_elsewhere(app, world):                            # the catch-up waits behind a long op
        folder("Archive").click()
        expect(rows).to_have_count(1)
    expect(rows).to_have_count(2)
    clean(page)


def test_a_catch_up_that_fails_stops_saying_its_reading_and_keeps_the_list(page, app, world):
    opened(page)
    rows = page.locator("#rows .row[data-key]")
    world.server.fail("UID SEARCH", user=w.ADA, times=None)
    # Archive was read as the world was made, and not since by this server, so opening it is due a catch-up.
    with held_elsewhere(app, world):
        page.locator('#folderrail .frow[data-folder="Archive"]').click()
        expect(page.locator("#list")).to_contain_text("reading the rest")
    expect(page.locator("#list")).not_to_contain_text("reading the rest")
    expect(rows).to_have_count(1)
    clean(page)


def test_a_folder_still_on_its_first_read_says_so_then_fills_in_by_itself(page, app, world):
    opened(page)
    world.server.deliver(w.ADA, "Junk", w.raw("ada-inbox-12-scam.eml"))
    rows = page.locator("#rows .row[data-key]")
    with held_elsewhere(app, world):
        page.locator('#folderrail .frow[data-folder="Junk"]').click()
        expect(page.locator("#rows")).to_contain_text("Reading this folder for the first time…", timeout=FIRST_READ)
        expect(rows).to_have_count(0)
    expect(rows).to_have_count(1)
    expect(page.locator("#rows")).not_to_contain_text("Reading this folder for the first time…")
    clean(page)


def test_a_first_read_counts_what_it_has_read_beside_the_sentence_and_goes_when_it_is_done(page, app, world):
    opened(page)
    world.server.deliver(w.ADA, "Junk", w.raw("ada-inbox-12-scam.eml"))
    stored = {"total": 100}

    def digest(route):
        answer = app.get("/api/digest").json     # asked here and now: one still being fetched as the test ends fails the next
        answer["stats"]["total"] = stored["total"]
        route.fulfill(json=answer)
    page.pw.route("**/api/digest", digest)
    count, sentence = page.locator("#firstReadCount"), page.locator("#rows [role=status]")
    with held_elsewhere(app, world):
        with page.pw.expect_response("**/api/digest"):   # where it counts from
            page.locator('#folderrail .frow[data-folder="Junk"]').click()
        expect(sentence).to_have_text("Reading this folder for the first time…", timeout=FIRST_READ)
        expect(count).to_have_count(0)
        stored["total"] = 101
        page.clock.run_for(3100)
        expect(count).to_have_text("Read 1 message so far…")
        stored["total"] = 1337
        page.clock.run_for(3100)
        expect(count).to_have_text("Read 1,237 messages so far…")
        expect(sentence).to_have_text("Reading this folder for the first time…")   # a screen reader hears the sentence, not each number
    expect(page.locator("#rows .row[data-key]")).to_have_count(1)
    expect(count).to_have_count(0)
    clean(page)


def test_a_folder_whose_first_read_fails_says_so_and_retry_reads_it(page, world):
    opened(page)
    world.server.deliver(w.ADA, "Junk", w.raw("ada-inbox-12-scam.eml"))
    world.server.fail("UID SEARCH", user=w.ADA, times=None)
    page.locator('#folderrail .frow[data-folder="Junk"]').click()
    expect(page.locator("#rows")).to_contain_text("Couldn’t sync this folder.")
    world.server.clear_faults()
    page.locator("#rows").get_by_role("button", name="Retry").click()
    expect(page.locator("#rows .row[data-key]")).to_have_count(1)
    expect(page.locator("#rows")).not_to_contain_text("Couldn’t sync this folder.")
    clean(page)


def test_a_first_read_that_fails_after_saying_its_reading_says_so_and_only_a_person_tries_again(page, app, world):
    opened(page)
    world.server.deliver(w.ADA, "Junk", w.raw("ada-inbox-12-scam.eml"))
    world.server.fail("UID SEARCH", user=w.ADA, times=None)
    with held_elsewhere(app, world):
        page.locator('#folderrail .frow[data-folder="Junk"]').click()
        expect(page.locator("#rows")).to_contain_text("Reading this folder for the first time…", timeout=FIRST_READ)
    expect(page.locator("#rows")).to_contain_text("Couldn’t sync this folder.")
    page.wait_for_timeout(500)      # this watches for a loop: one that went round would have logged in many times by now
    assert len([s for s in world.server.commands_for(w.ADA, "UID SEARCH") if s["mailbox"] == "Junk"]) == 1
    world.server.clear_faults()
    page.locator("#rows").get_by_role("button", name="Retry").click()
    expect(page.locator("#rows .row[data-key]")).to_have_count(1)
    clean(page)


def test_an_inbox_whose_first_read_fails_stops_all_inboxes_saying_its_reading_and_isnt_read_again(page, app, world):
    """All inboxes answers from what is stored while an Inbox's first read goes on. That read joins the
    account's sync, which holds no gate, and the Inbox's own server is slow
    to answer it here, so it is still reading when the list comes; then it fails."""
    import stored as store
    with app.stopped():                                         # an inbox never read yet
        c = store.conn()
        try:
            store.set_scan_state(c, w.ADA, "INBOX", "never")
            c.commit()
        finally:
            c.close()
    world.server.fail("UID SEARCH", user=w.ADA, times=None)
    world.server.hold("EXAMINE", user=w.ADA, when=lambda args: bool(args) and str(args[0]) == "INBOX")
    try:
        page.goto("/all")
        expect(page.locator("#list")).to_contain_text("reading the rest")
        assert world.server.held(), "the Inbox's first read never reached its server"
    finally:
        world.server.let_go()
    expect(page.locator("#list")).not_to_contain_text("reading the rest")
    page.wait_for_timeout(500)      # this watches for a loop: one that went round would have logged in many times by now
    assert len([s for s in world.server.commands_for(w.ADA, "UID SEARCH") if s["mailbox"] == "INBOX"]) == 1
    page.get_by_role("tab", name=re.compile("^Everything")).click()
    expect(page.locator("#rows .row[data-key]").first).to_be_visible()   # what is stored stays
    clean(page)


def test_a_browser_gone_offline_still_reaches_its_own_server(page, app, world):
    page.goto(f"/m/{w.ADA}/INBOX")
    archive = page.locator("#folderrail .frow", has_text=re.compile("^Archive"))
    expect(archive).to_be_visible()
    page.evaluate("window.dispatchEvent(new Event('offline'))")  # the Wi-Fi went; the server is on this machine
    archive.click()
    expect(page.locator("#rows .row[data-key]")).to_have_count(1)
    clean(page)

def test_a_tab_nobody_is_looking_at_counts_as_no_one_and_reads_what_it_missed_on_return(page, app, world, ai):
    from urllib.parse import urlsplit
    from server_constants import UNATTENDED
    page.pw.add_init_script(AWAY + STREAM)
    with page.pw.expect_response("**/api/digest*"):
        page.goto(f"/m/{w.ADA}/Archive")
    expect(page.frame_locator("iframe.rd-iframe").locator("body")).to_contain_text("log cabin")   # the folder opened its first message
    stream_open(page)
    page.evaluate("window.heard = []; for (const t of ['sync-done', 'folder-synced', 'new-mail']) "
                  "window.stream.addEventListener(t, () => window.heard.push(t))")
    page.evaluate("window.away = true")
    asked = []
    page.on("request", lambda r: asked.append((r.method, urlsplit(r.url).path)))
    # A folder's first read ends in folder-synced, and the sync of every account in sync-done for each and new-mail for Ada.
    world.server.deliver(w.ADA, "Junk", w.raw("ada-inbox-12-scam.eml"))
    assert app.folder(w.ADA, "Junk")
    app.settle()
    new_mail(app, world, 1)
    page.pw.wait_for_function("() => ['folder-synced', 'new-mail'].every((t) => heard.includes(t)) "
                              "&& heard.filter((t) => t === 'sync-done').length >= 3")      # all of them have arrived
    expect(page.pw).to_have_title("(1) MailMind")
    page.clock.run_for(61_000)                                  # the digest's delay, the headline's, and a minute of timers
    page.heard_all_asked()
    read = {path for method, path in asked if method == "GET" and path.startswith("/api/")}
    assert read <= {"/api/events", "/api/folders", "/api/outbox", "/api/pending", "/api/upcoming"}, "it reads what it shows"
    assert {path for method, path in asked if method == "POST"} <= UNATTENDED, "someone is counted as here"
    page.evaluate("window.away = false; document.dispatchEvent(new Event('visibilitychange', { bubbles: true }))")
    until(page, lambda: {("GET", "/api/digest"), ("POST", "/api/view/open")} <= set(asked), "what it missed was never read")
    page.clock.run_for(1_600)
    until(page, lambda: "/api/briefing/since" in {path for _, path in asked}, "the pill's line was never asked for")
    clean(page)

def test_a_digest_that_wont_come_says_the_server_cant_be_reached_and_offers_retry(page, app, world):
    page.route("**/api/digest*", lambda route: route.abort())
    page.goto("/")
    expect(page.locator("#rows")).to_contain_text("Couldn\u2019t reach the server.")
    page.unroute("**/api/digest*")
    page.locator("#dgRetry").click()
    expect(page.locator("#rows")).to_contain_text("Today\u2019s brief")
    assert all("ERR_FAILED" in p for p in page.problems), page.problems
    page.problems.clear()
    assert page.blocked == [], page.blocked


def test_a_digest_that_wont_come_is_tried_again_by_itself(page, app, world):
    page.route("**/api/digest*", lambda route: route.abort())
    page.goto("/")
    expect(page.locator("#rows")).to_contain_text("Couldn\u2019t reach the server.")
    page.unroute("**/api/digest*")
    page.clock.run_for(5_100)
    expect(page.locator("#rows")).to_contain_text("Today\u2019s brief")
    page.problems.clear()
    assert page.blocked == [], page.blocked

def test_a_list_or_a_search_that_fails_says_so(page, app, world):
    page.goto(f"/m/{w.ADA}/INBOX")
    archive = page.locator("#folderrail .frow", has_text=re.compile("^Archive"))
    expect(archive).to_be_visible()
    page.route("**/api/view/*", lambda route: route.abort())
    archive.click()
    expect(page.locator("#rows")).to_contain_text("Couldn\u2019t load messages.")
    page.unroute("**/api/view/*")
    page.locator("#rows .btn-retry").click()
    expect(page.locator("#rows .row[data-key]")).to_have_count(1)
    # A search is a view the page opens: its open fails, and no other list's.
    page.route("**/api/view/open", lambda route: route.abort() if route.request.post_data_json["list"]["kind"] == "search" else route.continue_())
    page.locator("#search").fill("lunch")
    page.keyboard.press("Enter")
    expect(page.locator("#rows")).to_contain_text("Search failed.")
    assert all("ERR_FAILED" in p for p in page.problems), page.problems
    page.problems.clear()
    assert page.blocked == [], page.blocked

def test_the_question_mark_opens_help_over_settings_and_escape_comes_back(page, world):
    opened(page)
    page.locator("#settingsBtn").click()
    title = page.get_by_role("heading", name="Settings", exact=True)
    expect(title).to_be_visible()
    page.keyboard.press("?")
    keys = page.get_by_role("dialog", name="Keyboard")
    expect(keys).to_be_visible()
    page.keyboard.press("Escape")
    expect(keys).to_be_hidden()
    expect(title).to_be_visible()
    clean(page)

def test_a_custom_send_time_already_gone_says_pick_a_future_one(page, world):
    opened(page)
    page.locator("#composeBtn").click()
    page.locator("#cmpSchedule").click()
    page.locator("#slWhen").fill("2026-01-01T09:00")
    expect(page.locator("#toast")).to_have_text("Pick a future time")
    expect(page.locator("#slWhen")).to_be_visible()             # still choosing
    clean(page)


def test_a_hidden_tab_still_reads_what_its_meeting_reminder_needs(page):
    page.pw.add_init_script(AWAY)
    opened(page)
    page.evaluate("window.away = true")
    asked = []
    page.on("request", lambda r: asked.append(r.url) if "/api/upcoming" in r.url else None)
    page.clock.run_for(61_000)
    until(page, lambda: asked, "an invite that came while the tab was hidden would never remind anyone")
    clean(page)


def test_marked_search_results_mute_their_threads(page, world):
    opened(page)
    box = page.get_by_role("combobox", name="Search")
    box.fill("from:lin")
    box.press("Enter")
    one = page.locator("#rows .row[data-key]").first
    expect(one).to_be_visible()
    one.hover()
    one.locator(".cbx").click()
    page.locator(".bulkbar").get_by_role("button", name="More for the marked messages").click()
    page.get_by_role("menuitem", name="Mute").click()
    expect(page.locator("#toast")).to_have_text("Muted 1 thread")
    expect(one).to_be_visible()                           # a search goes on finding what is muted
    clean(page)


def test_a_saved_view_can_be_removed_from_the_keyboard(page):
    page.pw.on("dialog", lambda d: d.accept("Lunch"))           # it asks what to call the view
    opened(page)
    box = page.get_by_role("combobox", name="Search")
    box.fill("from:lin")
    box.press("Enter")
    page.locator("#clientCtx .ctx-save").click()
    saved = page.locator("#folderrail .vrow")                   # what a person saved, and only that, can go
    expect(saved).to_have_count(1)
    box.blur()
    page.keyboard.press("[")                                    # a narrow rail shows only icons, and no way to remove a view
    remove = page.get_by_role("button", name="Remove view")
    remove.focus()
    expect(remove).to_be_focused()
    page.keyboard.press("Enter")
    expect(saved).to_have_count(0)
    clean(page)


# -- Esc backs out one step, which the owner chose on 2026-11-07 ------------------------------------

def test_escape_closes_a_message_before_it_leaves_the_search_it_was_opened_from(page, world):
    opened(page)
    box = page.get_by_role("combobox", name="Search")
    box.fill("lunch")
    box.press("Enter")
    page.expect_where("search")
    page.get_by_role("option").first.click()
    expect(page.locator("#bodyframe, iframe").first).to_be_visible()
    box.blur()
    page.keyboard.press("Escape")                               # the message, and the search stays
    expect(page.locator("#bodyframe, iframe")).to_have_count(0)
    page.expect_where("search")
    expect(page.get_by_role("option").first).to_be_visible()
    page.keyboard.press("Escape")                               # then the search
    page.expect_where("search", present=False)
    clean(page)


def test_escape_closes_a_message_on_a_desktop(page, world):
    opened(page)
    expect(page.locator("#bodyframe, iframe")).to_have_count(0)
    page.get_by_role("option").first.click()
    expect(page.locator("#bodyframe, iframe").first).to_be_visible()
    page.keyboard.press("Escape")
    expect(page.locator("#bodyframe, iframe")).to_have_count(0)
    expect(page.get_by_role("option").first).to_be_visible()
    clean(page)


def test_escape_in_the_search_box_clears_the_search_and_goes_home(page, world):
    opened(page)
    box = page.get_by_role("combobox", name="Search")
    box.fill("lunch")
    box.press("Enter")
    page.expect_where("search")
    box.focus()
    box.press("Escape")
    page.expect_where("search", present=False)
    expect(box).to_have_value("")
    expect(page.get_by_role("option").first).to_be_visible()
    clean(page)

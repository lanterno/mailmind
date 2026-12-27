"""The composer, on the fictional world.

The rules these lean on are also pinned without a browser in web/src/features/compose/machine.test.ts.
"""
import base64
import email
import email.policy
import re
from datetime import timedelta
from urllib.parse import urlsplit

import pytest
from playwright.sync_api import expect

from fakes import anthropic_api as fa
from fixtures import world as w
from server_constants import OUTBOX_BACKOFF_CAP, OUTBOX_MAX_ATTEMPTS

pytestmark = pytest.mark.browser

RECEIPT = "ada-inbox-05-receipt.eml"
LUNCH = ("ada-inbox-01-lunch.eml", "ada-inbox-02-lunch-confirm.eml")
INVITE = "ada-inbox-06-outlook-invite.eml"
FORWARD = "ada-inbox-07-forward-rfc822.eml"
LIN = "lin@example.test"
# What the page sends through: each answer says how long the server holds the message for Undo.
SENDS = ("/api/send", "/api/invite/rsvp")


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
    page.sends = []
    page.pw.on("response", lambda r: page.sends.append(r) if urlsplit(r.url).path in SENDS else None)
    page.goto("/")
    page.get_by_role("tab", name=re.compile("^Everything")).click()
    expect(page.get_by_role("option").first).to_be_visible()
    return page


def row(page, world, name):
    assert world.pk(name) is not None, f"{name} has no row in the database"
    return page.locator('#rows .row[data-key="{key}"][data-folder="{folder}"]'.format(**world.copy(name)))


def body(page):
    return page.get_by_role("textbox", name="message body")


def subject(page):
    return page.get_by_role("textbox", name="subject")


def to(page):
    return page.get_by_role("combobox", name="To")


def send_button(page):
    return page.locator("#cmpSend")


def writing(page, addr, subj, text):
    page.keyboard.press("c")
    to(page).fill(addr)
    subject(page).fill(subj)
    body(page).fill(text)


def compose(page, addr, subj, text):
    writing(page, addr, subj, text)
    send_button(page).click()


def let_undo_pass(page):
    float_ = page.locator("#sendFloat")
    expect(float_).to_contain_text("Sending in 10s")
    # "Sent" stays up for 2.4 s of the page's clock, which a busy machine can spend between two steps here: the clock is held
    # from here, and runs as many seconds as the countdown still says.
    page.hold()
    page.clock.run_for(seconds_left(float_) * 1_000)
    expect(float_).to_contain_text("Sent")
    page.clock.resume()


def seconds_left(float_):
    return int(re.search(r"Sending in (\d+)s", float_.inner_text())[1])


def due(app, page):
    """The Undo window the page's last send was answered with passes on the server's clock, and the server runs an
    outbox pass."""
    until(page, lambda: page.sends, "no send was answered")      # the row is queued before the page hears the answer
    app.clock.shift(timedelta(seconds=page.sends[-1].json()["undo_seconds"] + 1))
    app.work("outbox")


def copies(world, subj):
    with world.server.lock:
        return [m.raw for m in world.server.mailbox(w.ADA, "Drafts").messages.values() if subj.encode() in m.raw]


class Held:
    """The page's requests to `path` wait here until let go, as they would on a slow server."""

    def __init__(self, page, path):
        self.routes, self.holding = [], True
        page.route(f"**{path}", self._arrived)

    def _arrived(self, route):
        if self.holding:
            self.routes.append(route)
        else:
            route.fallback()

    def let_go(self):
        self.holding = False
        for r in self.routes:
            r.fallback()
        self.routes.clear()


def open_folder(page, account, folder):
    page.goto(f"/m/{account}/{folder}")


def spent_the_daily_limit(app):
    """Today's spend at the $15 limit, in the ledger the database keeps, so written while the server is stopped."""
    import time
    from datetime import date
    import stored as store
    now = time.time()
    with app.stopped():
        store.record_spend(date.fromtimestamp(now).isoformat(), "ask", "claude-opus-5-5", "claude-opus-5-5", "ok",
                           15_000_000, int(now))


# ── sending ─────────────────────────────────────────────────────────────

def test_compose_send_undo_then_send(page, app, world):
    opened(page)
    compose(page, LIN, "Fabric order", "Hi Lin, the linen came in.")
    float_ = page.locator("#sendFloat")
    expect(float_).to_contain_text("Sending in")
    float_.get_by_role("button", name="Undo").click()
    expect(subject(page)).to_have_value("Fabric order")
    expect(body(page)).to_have_value(re.compile("the linen came in"))
    assert [o["state"] for o in app.get("/api/outbox").json["items"]] == []
    send_button(page).click()
    let_undo_pass(page)
    due(app, page)
    [sent] = world.smtp.messages
    assert sent.rcpts == [LIN] and b"Subject: Fabric order" in sent.data
    clean(page)


def test_the_compose_button_opens_a_new_message_at_to_and_keys_stay_out_of_the_way(page, world):
    opened(page)
    page.locator("#composeBtn").click()
    expect(page.get_by_role("heading", name="New message")).to_be_visible()
    assert page.evaluate("document.activeElement.classList.contains('ci')")
    page.keyboard.type("e")                                 # into To, and no archive
    expect(to(page)).to_have_value("e")
    page.keyboard.press("Backspace")                        # half an address would be saved on closing, and refused
    page.keyboard.press("Escape")
    expect(subject(page)).to_be_hidden()
    clean(page)


def test_opening_the_composer_never_takes_focus_back(page, world):
    opened(page)
    page.keyboard.press("c")
    subject(page).focus()
    page.clock.run_for(120)                                 # any timer the opening set has gone off
    assert page.evaluate("document.activeElement.id") == "cmpSubject"
    clean(page)


def test_a_reply_answers_the_sender_and_threads(page, app, world):
    opened(page)
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    page.locator('#reader [data-tca="reply"],#reader [data-ca="reply"]').click()
    expect(page.get_by_role("heading", name="Reply", exact=True)).to_be_visible()
    expect(page.locator("#cmpTo .cm-chip")).to_have_count(1)
    assert page.evaluate("document.activeElement.id") == "cmpBody"
    body(page).fill("See you there.")
    send_button(page).click()
    let_undo_pass(page)
    due(app, page)
    [sent] = world.smtp.messages
    assert b"In-Reply-To:" in sent.data and b"See you there." in sent.data
    clean(page)


def reading_lunch(page, world):
    opened(page)
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".ireply-say")).to_have_text("Reply to Lin…")
    return page


def test_a_reply_is_written_under_its_message_and_pops_out_as_it_stands(page, world):
    reading_lunch(page, world)
    page.locator(".ireply-line").click()
    here = page.locator("#reader #composeModal")
    expect(here).to_be_visible()
    expect(page.locator(".ireply-line")).to_have_count(0)
    expect(page.locator('[role="dialog"]')).to_have_count(0)                 # no window over the mail
    page.keyboard.type("See you there")
    page.keyboard.press("Home")
    page.keyboard.type("Yes! ")
    page.get_by_role("button", name="Pop out").click()
    expect(page.get_by_role("dialog", name="Reply")).to_be_visible()
    expect(here).to_have_count(0)
    expect(subject(page)).to_have_value(re.compile("^Re: "))
    page.keyboard.type("Of course. ")                                        # the cursor is where it was
    expect(body(page)).to_have_value(re.compile("^Yes! Of course. See you there"))
    clean(page)


def test_going_on_to_another_message_saves_the_reply_under_the_one_before(page, world):
    reading_lunch(page, world)
    page.keyboard.press("r")
    expect(page.locator("#reader #composeModal")).to_be_visible()
    page.keyboard.type("See you there")
    page.locator("#rows .row[data-key]").filter(has_text="Your receipt for order 1042").click()
    expect(page.locator(".rd-subj")).to_contain_text("receipt")
    expect(page.locator("#composeModal")).to_have_count(0)
    until(page, lambda: copies(world, "Lunch"), "the reply was never saved")
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".ireply-line")).to_be_visible()
    page.keyboard.press("r")
    expect(body(page)).to_have_value(re.compile("^See you there"))
    clean(page)


def test_a_new_message_started_beside_a_reply_saves_the_reply_first(page, world):
    reading_lunch(page, world)
    page.keyboard.press("r")
    expect(page.locator("#reader #composeModal")).to_be_visible()
    page.keyboard.type("See you there")
    page.get_by_role("button", name=re.compile("^Compose")).click()
    expect(page.get_by_role("dialog", name="New message")).to_be_visible()
    until(page, lambda: copies(world, "Lunch"), "the reply was never saved")
    clean(page)


def test_the_apps_keys_act_beside_a_reply_and_never_from_in_it(page, world):
    reading_lunch(page, world)
    page.keyboard.press("r")
    expect(page.locator("#reader #composeModal")).to_be_visible()
    page.locator("#cmpSnippetsBtn").focus()
    page.keyboard.press("e")                                                 # on one of its buttons: it files nothing
    page.wait_for_timeout(200)
    expect(row(page, world, LUNCH[1])).to_be_visible()
    expect(page.locator("#reader #composeModal")).to_be_visible()
    page.locator("#rows .rows-box").focus()
    page.keyboard.press("r")                                                 # from the list, r goes back to it
    until(page, lambda: page.evaluate("document.activeElement.id") == "cmpBody", "r never went back to the reply")
    page.locator("#rows .rows-box").focus()
    page.keyboard.press("k")
    expect(page.locator("#composeModal")).to_have_count(0)
    clean(page)


def test_a_reply_on_a_phone_has_the_whole_screen(page, world):
    page.pw.set_viewport_size({"width": 390, "height": 844})
    opened(page)
    row(page, world, LUNCH[1]).click()
    page.locator(".ireply-line").click()
    expect(page.get_by_role("dialog", name="Reply")).to_be_visible()
    expect(page.locator("#reader #composeModal")).to_have_count(0)
    clean(page)


@pytest.mark.parametrize("answering", [False, True], ids=["new", "reply"])
def test_on_a_phone_the_composer_fills_the_screen_and_every_button_is_on_it(page, world, answering):
    page.pw.set_viewport_size({"width": 390, "height": 844})
    opened(page)
    if answering:
        row(page, world, LUNCH[1]).click()
        page.locator(".ireply-line").click()
    else:
        page.get_by_role("button", name=re.compile("^Compose")).click()
    box = page.locator("#composeModal")
    expect(box).to_be_visible()
    assert box.bounding_box() == {"x": 0, "y": 0, "width": 390, "height": 844}
    for button in box.get_by_role("button").all():
        if button.is_visible() and not button.evaluate("b => !!b.closest('.cmp-airow')"):      # the rewrites scroll across
            at = button.bounding_box()
            assert at["x"] >= 0 and at["x"] + at["width"] <= 390 and at["y"] + at["height"] <= 844, (button.inner_text(), at)
    expect(send_button(page)).to_be_in_viewport(ratio=1)
    clean(page)


def test_keys_reply_reply_all_and_forward(page, world):
    opened(page)
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    page.keyboard.press("r")
    expect(page.get_by_role("heading", name="Reply", exact=True)).to_be_visible()
    page.keyboard.press("Escape")
    expect(page.locator("#composeModal")).to_have_count(0)
    page.keyboard.press("a")
    expect(page.get_by_role("heading", name="Reply all")).to_be_visible()
    page.keyboard.press("Escape")
    expect(page.locator("#composeModal")).to_have_count(0)
    page.keyboard.press("f")
    expect(page.get_by_role("heading", name="Forward")).to_be_visible()
    expect(subject(page)).to_have_value(re.compile("^Fwd: "))
    assert page.locator("#cmpTo .cm-chip").count() == 0
    clean(page)


def test_the_palette_offers_compose_and_reply(page, world):
    opened(page)
    row(page, world, RECEIPT).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    page.keyboard.press("ControlOrMeta+k")
    page.get_by_role("combobox", name="Command").fill("reply all")
    page.keyboard.press("Enter")
    expect(page.get_by_role("heading", name="Reply all")).to_be_visible()
    clean(page)


def test_a_forward_saved_once_shows_its_files_as_its_own(page, world):
    opened(page)
    row(page, world, FORWARD).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    page.keyboard.press("f")
    quote = page.locator("#cmpQToggle")
    expect(quote).to_contain_text("attachment")
    body(page).fill("For you.")
    page.keyboard.press("Control+s")
    expect(page.locator("#cmpAttach .cmp-att")).to_have_count(1)
    expect(quote).not_to_contain_text("attachment")
    clean(page)


def test_a_reply_saved_once_goes_out_after_its_originals_row_went(page, app, world):
    opened(page)
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    page.keyboard.press("r")
    body(page).fill("See you there.")
    page.keyboard.press("Control+s")
    expect(page.locator("#cmpSaved")).to_contain_text("Saved")
    # Filed from another tab: its row follows the copy to the Archive once the server holds the move. Then another
    # client deletes it there, and once a reconcile finds it gone no folder stored has a copy.
    assert app.file("archive", world.copy(LUNCH[1])).status == 200
    app.settle()                                           # its try, after the answer
    [filed] = world.where(LUNCH[1])["db"]
    assert filed["folder"] == "Archive"
    with world.server.lock:
        world.server.mailbox(w.ADA, "Archive").messages.pop(filed["uid"])

    def pruned():                                          # the ghost pruner's round, which yields while the page reads
        app.work("reconcile", w.ADA)
        return world.where(LUNCH[1])["db"] == []
    until(page, pruned, "the ghost was never pruned")
    send_button(page).click()
    let_undo_pass(page)
    due(app, page)
    [sent] = world.smtp.messages
    assert b"In-Reply-To:" in sent.data and b"See you there." in sent.data
    clean(page)


def test_a_quoted_message_folds_and_opens(page, world):
    opened(page)
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    page.keyboard.press("r")
    toggle = page.locator("#cmpQToggle")
    expect(toggle).to_contain_text("▸ quoted message")
    expect(page.locator("#cmpQBody")).to_be_hidden()
    toggle.click()
    expect(toggle).to_contain_text("▾ quoted message")
    expect(page.locator("#cmpQBody")).to_be_visible()
    clean(page)


# ── saving ──────────────────────────────────────────────────────────────

def test_an_untouched_reply_closes_with_nothing_saved(page, world):
    opened(page)
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    asked = []
    page.on("request", lambda r: asked.append(r.url) if r.url.endswith("/api/draft") else None)
    page.keyboard.press("r")
    expect(body(page)).to_be_visible()
    page.keyboard.press("Escape")
    expect(body(page)).to_be_hidden()
    page.heard_all_asked()                                  # a closing save is asked for as it closes
    assert asked == []
    clean(page)


def test_a_message_whose_closing_save_fails_stays_a_click_away(page, world):
    opened(page)
    writing(page, LIN, "Thread colours", "Which blue did you mean?")
    page.pw.route("**/api/draft", lambda route: route.fulfill(status=500, body="{}"))   # a server away wouldn't do it
    page.keyboard.press("Escape")
    float_ = page.locator("#sendFloat")
    expect(float_).to_contain_text("Your message couldn’t be saved")
    expect(body(page)).to_be_hidden()
    expect(page.get_by_role("status").filter(has=float_)).to_contain_text("Your message couldn’t be saved")
    assert page.problems and all("500" in x for x in page.problems)   # the save's answer, as the console logs it
    page.problems.clear()
    page.pw.unroute("**/api/draft")
    float_.get_by_role("button", name="Edit").click()
    expect(body(page)).to_have_value("Which blue did you mean?")
    expect(subject(page)).to_have_value("Thread colours")
    expect(float_).to_have_count(0)
    page.keyboard.press("Escape")                         # nothing else holds it, so closing it saves it
    until(page, lambda: len(copies(world, "Thread colours")) == 1, "the reopened message saved")
    clean(page)


def test_a_draft_the_server_wont_take_waits_in_the_tray_and_opens_from_it(page, app, world):
    opened(page)
    world.server.fail("APPEND", user=w.ADA, times=None)
    writing(page, LIN, "Thread colours", "Which blue did you mean?")
    page.keyboard.press("Escape")                         # closing saves: here, and the server says no
    button = page.locator("#outboxBtn")
    expect(button).to_be_visible()
    button.click()
    fly = page.locator("#outboxFly")
    expect(fly).to_contain_text("Drafts waiting")
    expect(fly).to_contain_text("Thread colours")
    fly.get_by_role("button", name="Edit").click()
    expect(body(page)).to_have_value("Which blue did you mean?")
    page.keyboard.press("Escape")
    world.server.clear_faults()
    app.clock.shift(timedelta(minutes=2))

    def pushed():                                          # the closing save may still be on its way
        app.work("drafts")
        return len(copies(world, "Thread colours")) == 1
    until(page, pushed, "the job pushed it")
    expect(button).to_be_hidden()
    clean(page)


def test_typing_during_a_save_is_saved_when_the_composer_closes(page, world):
    opened(page)
    writing(page, LIN, "Thread colours", "Which blue")
    held = Held(page, "/api/draft")
    page.keyboard.press("Control+s")
    until(page, lambda: held.routes, "the save reached the network")
    body(page).press_sequentially(" did you mean?")
    held.let_go()
    expect(page.locator("#cmpSaved")).to_contain_text("Saved")
    until(page, lambda: len(copies(world, "Thread colours")) == 1, "the first save landed")
    page.keyboard.press("Escape")
    # The closing save's copy is put up before the first save's is taken down: wait for the one it ends with.
    until(page, lambda: [b"did you mean?" in c for c in copies(world, "Thread colours")] == [True],
          "the typing saved in place of the first save")
    clean(page)


def test_removing_a_recipient_is_an_edit_a_close_saves(page, world):
    opened(page)
    writing(page, f"{LIN}, noor@example.test", "Thread colours", "Which blue did you mean?")
    page.keyboard.press("Control+s")
    until(page, lambda: len(copies(world, "Thread colours")) == 1, "the save landed")
    expect(page.locator("#cmpSaved")).to_contain_text("Saved")
    page.get_by_role("button", name=re.compile("^Remove noor@example.test")).click()
    page.keyboard.press("Escape")
    until(page, lambda: all(b"noor@" not in c for c in copies(world, "Thread colours")), "the removal saved")
    assert len(copies(world, "Thread colours")) == 1
    clean(page)


def test_saves_of_one_composer_go_in_turn(page, world):
    opened(page)
    writing(page, LIN, "Thread colours", "Which blue did you mean?")
    held = Held(page, "/api/draft")
    page.keyboard.press("Control+s")
    until(page, lambda: held.routes, "the first save reached the network")
    body(page).press_sequentially(" The dark one?")
    page.keyboard.press("Control+s")
    page.heard_all_asked()
    assert len(held.routes) == 1                          # the second waits for the first's answer
    asked = []
    page.on("request", lambda r: asked.append(r.post_data_json) if r.url.endswith("/api/draft") else None)
    held.let_go()
    until(page, lambda: asked, "the second save went")
    assert asked[0]["draft_id"]                           # and names the copy the first left
    # The second copy is put up before the first is taken down: wait for the one it ends with.
    until(page, lambda: [b"The dark one?" in c for c in copies(world, "Thread colours")] == [True],
          "the second save landed in place of the first")
    clean(page)


def test_a_send_during_a_first_save_leaves_no_copy_behind(page, app, world):
    opened(page)
    writing(page, LIN, "Thread colours", "Which blue did you mean?")
    held = Held(page, "/api/draft")
    page.keyboard.press("Control+s")
    until(page, lambda: held.routes, "the save reached the network")
    asked = []
    page.on("request", lambda r: asked.append(r.post_data_json) if r.url.endswith("/api/send") else None)
    send_button(page).click()
    page.heard_all_asked()
    assert asked == []                                    # the send waits to learn which copy it replaces
    held.let_go()
    until(page, lambda: asked, "the send went")
    assert asked[0]["draft_id"]
    let_undo_pass(page)
    due(app, page)
    assert copies(world, "Thread colours") == []
    assert [m.rcpts for m in world.smtp.messages] == [[LIN]]
    clean(page)


def test_autosave_writes_it_down_here_and_the_server_gets_it_a_minute_on(page, app, world):
    opened(page)
    writing(page, LIN, "Thread colours", "Which blue did you mean?")
    page.clock.run_for(8_500)
    expect(page.locator("#cmpSaved")).to_contain_text("Saved")
    assert copies(world, "Thread colours") == []
    app.clock.shift(timedelta(minutes=2))

    def pushed():                                          # a pass gives way to what holds the account's gate, such as
        app.work("drafts")                                 # the folder lists the page asked for as it opened, and the
        return len(copies(world, "Thread colours")) == 1   # next has it
    until(page, pushed, "the job never pushed it")
    clean(page)


def test_a_message_reopened_by_undo_send_is_saved_when_closed(page, world):
    opened(page)
    compose(page, LIN, "Thread colours", "Which blue did you mean?")
    page.locator("#sfUndo").click()
    expect(body(page)).to_have_value("Which blue did you mean?")
    page.keyboard.press("Escape")
    until(page, lambda: len(copies(world, "Thread colours")) == 1, "the reopened message saved")
    clean(page)


# ── drafts ──────────────────────────────────────────────────────────────

def test_reopen_a_saved_draft(page, world):
    open_folder(page, w.BEA, "Drafts")
    draft = row(page, world, "bea-drafts-01-apple-mail.eml")
    expect(draft).to_contain_text("Re: Contract draft v2")
    draft.click()
    page.locator('#reader [data-ca="edit"]').click()
    expect(subject(page)).to_have_value("Re: Contract draft v2")
    expect(body(page)).to_have_value(re.compile("my comments are in the attached file"))
    expect(page.locator("#cmpTo")).to_contain_text("ivo@harbor.example.test")
    clean(page)


def test_a_reopened_drafts_chip_that_isnt_an_address_shows_and_holds_send(page, world):
    opened(page)
    writing(page, "bob@example", "Kiln rota", "Which week is mine?")
    page.keyboard.press("Escape")                         # closing saves it, chip and all
    until(page, lambda: len(copies(world, "Kiln rota")) == 1, "the draft saved")
    open_folder(page, w.ADA, "Drafts")
    page.locator("#rows .row").filter(has_text="Kiln rota").click()
    page.locator('#reader [data-ca="edit"]').click()
    expect(page.locator("#cmpTo .cm-chip.bad")).to_contain_text("bob@example")
    send_button(page).click()
    expect(page.locator("#cmpGuard")).to_contain_text("“bob@example” isn’t a valid address.")
    assert world.smtp.messages == []
    clean(page)


def test_a_draft_replaced_or_discarded_leaves_the_list_at_once(page, world):
    open_folder(page, w.BEA, "Drafts")
    row(page, world, "bea-drafts-01-apple-mail.eml").click()
    page.locator('#reader [data-ca="edit"]').click()
    subject(page).fill("Re: Contract draft v3")
    page.keyboard.press("Escape")
    rows = page.locator("#rows")
    expect(rows).to_contain_text("Re: Contract draft v3")
    expect(rows).not_to_contain_text("Re: Contract draft v2")
    expect(page.locator("#reader")).to_contain_text("Re: Contract draft v3")   # no reader left on the copy that went
    page.locator('#reader [data-ca="edit"]').click()
    page.get_by_role("button", name="Discard").click()
    expect(rows).not_to_contain_text("Re: Contract draft")
    expect(page.locator("#reader")).not_to_contain_text("Re: Contract draft")      # nor on the last one, thrown away
    clean(page)


# What the server files, it stores before it says so, so a list on screen hears it from its view and none is opened
# again.
def test_a_draft_saved_while_drafts_is_on_screen_shows_there_with_nothing_opened_again(page, app, world):
    open_folder(page, w.ADA, "Drafts")
    rows = page.locator("#rows")
    expect(rows).to_contain_text("Notes for the review")
    app.settle()
    lists = page.views("open")
    writing(page, LIN, "Thread colours", "Which blue did you mean?")
    page.keyboard.press("Escape")                         # closing saves it on the server
    expect(rows).to_contain_text("Thread colours")
    # One the push job sends later, with no composer left to say so.
    saved = app.post("/api/draft", {"account": w.ADA, "mode": "new", "to": [LIN], "subject": "Kiln rota",
                                    "text": "Which week?", "autosave": True})
    assert saved.json["pushed"] is False
    app.clock.shift(timedelta(minutes=2))
    app.work("drafts")
    expect(rows).to_contain_text("Kiln rota")
    assert lists == []
    clean(page)


def test_a_message_sent_while_sent_is_on_screen_shows_there_once_it_goes(page, app, world):
    opened(page)
    open_folder(page, w.ADA, "Sent")
    rows = page.locator("#rows")
    expect(page.locator("#rows .row").first).to_be_visible()
    app.settle()
    lists = page.views("open")
    writing(page, LIN, "Fabric order", "Two metres of the blue.")
    send_button(page).click()
    due(app, page)
    expect(rows).to_contain_text("Fabric order")
    assert lists == []
    clean(page)


def test_a_reply_sent_shows_in_the_conversation_open_once_it_goes(page, app, world):
    opened(page)
    row(page, world, LUNCH[1]).click()
    turns = page.locator("#thread .tmsg")
    expect(turns).to_have_count(3)
    page.keyboard.press("r")
    body(page).fill("Noon it is.")
    send_button(page).click()
    due(app, page)
    expect(turns).to_have_count(4)
    page.keyboard.press("r")                              # it still answers Lin, not the reply that just went
    expect(page.locator("#cmpTo")).to_contain_text(LIN)
    expect(page.locator("#cmpTo")).not_to_contain_text(w.ADA)
    clean(page)


def test_reply_opens_the_saved_reply_again_from_the_conversation_which_holds_it_now(page, world):
    opened(page)
    row(page, world, LUNCH[1]).click()
    turns = page.locator("#thread .tmsg")
    expect(turns).to_have_count(3)
    page.keyboard.press("r")
    body(page).fill("Noon, or so.")
    page.keyboard.press("Escape")                         # saved to Drafts
    expect(turns).to_have_count(4)
    page.keyboard.press("r")
    expect(body(page)).to_have_value("Noon, or so.")
    expect(page.locator("#cmpTo")).to_contain_text(LIN)
    page.get_by_role("button", name="Discard").click()
    expect(turns).to_have_count(3)
    clean(page)


# ── the send-time check ─────────────────────────────────────────────────

def test_nobody_to_send_to_holds_it_with_no_way_past(page, world):
    opened(page)
    page.keyboard.press("c")
    subject(page).fill("Fabric order")
    body(page).fill("Hi")
    send_button(page).click()
    guard = page.locator("#cmpGuard")
    expect(guard).to_contain_text("Not sent yet")
    expect(page.locator("#cmpGuardGo")).to_have_count(0)
    assert page.evaluate("document.activeElement.id") == "cmpGuard"
    page.keyboard.press("Escape")                         # keeps editing; a second Esc closes
    expect(guard).to_have_count(0)
    expect(body(page)).to_be_visible()
    assert world.smtp.messages == []
    clean(page)


def test_a_chip_that_isnt_an_address_goes_back_to_be_fixed(page, world):
    opened(page)
    page.keyboard.press("c")
    to(page).fill("not an address")
    to(page).press("Enter")
    subject(page).fill("x")
    send_button(page).click()
    guard = page.locator("#cmpGuard")
    expect(guard).to_be_visible()
    guard.locator(".cg-fix").click()
    expect(guard).to_have_count(0)
    expect(to(page)).to_have_value("not an address")
    expect(to(page)).to_be_focused()
    clean(page)


def test_an_empty_subject_is_asked_about_and_send_anyway_arms_after_a_moment(page, app, world):
    opened(page)
    writing(page, LIN, "", "Hi Lin")
    send_button(page).click()
    go = page.locator("#cmpGuardGo")
    expect(go).to_have_attribute("aria-disabled", "true")
    page.clock.run_for(800)
    expect(go).not_to_have_attribute("aria-disabled", "true")
    go.click()
    expect(body(page)).to_be_hidden()
    let_undo_pass(page)
    due(app, page)
    assert len(world.smtp.messages) == 1
    clean(page)


def test_a_mention_of_an_attachment_with_none_is_asked_about_and_an_edit_retires_the_check(page, world):
    opened(page)
    writing(page, LIN, "Fabric order", "The order is attached.")
    send_button(page).click()
    guard = page.locator("#cmpGuard")
    expect(guard).to_be_visible()
    body(page).fill("The order is in the post.")
    expect(guard).to_have_count(0)
    clean(page)


# ── later ───────────────────────────────────────────────────────────────

def test_a_send_that_failed_says_its_retrying_and_the_tray_tries_it_now(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric order", "Hi Lin")
    send_button(page).click()
    until(page, lambda: app.get("/api/outbox").json["items"], "it's queued")
    world.smtp.fail("MAIL")
    due(app, page)
    page.locator("#outboxBtn").click()
    fly = page.locator("#outboxFly")
    expect(fly).to_contain_text("retrying")
    expect(fly.get_by_role("button", name="Cancel")).to_be_visible()
    fly.get_by_role("button", name="Try now").click()
    until(page, lambda: not app.get("/api/outbox").json["items"][0]["retrying"], "it's asked for now")
    app.work("outbox")
    assert len(world.smtp.messages) == 1
    clean(page)


def test_send_later_schedules_and_the_tray_cancels_it(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric order", "Hi Lin")
    page.locator("#cmpSchedule").click()
    page.get_by_role("button", name="Tomorrow 8 AM").click()
    expect(page.locator("#sendFloat")).to_contain_text("Scheduled")
    expect(body(page)).to_be_hidden()
    button = page.locator("#outboxBtn")
    expect(button).to_be_visible()
    button.click()
    fly = page.locator("#outboxFly")
    expect(fly).to_contain_text("scheduled")
    expect(fly).to_contain_text("Fabric order")
    fly.get_by_role("button", name="Cancel").click()
    expect(page.locator("#toast")).to_contain_text("Send cancelled")
    until(page, lambda: app.get("/api/outbox").json["items"] == [], "the row went")
    clean(page)


def test_a_digit_picks_a_later_time(page, world):
    opened(page)
    writing(page, LIN, "Fabric order", "Hi Lin")
    page.locator("#cmpSchedule").click()
    expect(page.get_by_role("button", name="In 1 hour")).to_be_focused()
    page.keyboard.press("1")
    expect(page.locator("#sendFloat")).to_contain_text("Scheduled")
    clean(page)


# ── the tray ────────────────────────────────────────────────────────────

def test_a_send_with_no_answer_says_it_may_have_gone_and_only_a_person_sends_it_again(page, app, world):
    world.smtp.drop_after_data()
    opened(page)
    compose(page, LIN, "Thread colours", "Which blue did you mean?")
    let_undo_pass(page)
    due(app, page)
    assert len(world.smtp.messages) == 1
    button = page.locator("#outboxBtn")
    expect(button).to_be_visible()
    button.click()
    fly = page.locator("#outboxFly")
    expect(fly).to_contain_text("May have gone out")
    expect(fly).to_contain_text("unsure")
    app.clock.shift(timedelta(seconds=OUTBOX_BACKOFF_CAP + 1))
    app.work("outbox")
    assert len(world.smtp.messages) == 1
    fly.get_by_role("button", name="Send again").click()
    until(page, lambda: app.get("/api/outbox").json["items"][0]["state"] == "queued", "queued again")
    app.work("outbox")
    assert len(world.smtp.messages) == 2
    page.locator("#listTitle").click()                    # the tray stays up while it's open, whatever it holds
    expect(fly).to_be_hidden()
    expect(button).to_be_hidden()
    clean(page)


def give_up_on_a_send(page, app, world):
    world.smtp.fail("RCPT", "451 4.3.0 try again later", times=None)
    opened(page)
    compose(page, LIN, "Thread colours", "Which blue did you mean?")
    let_undo_pass(page)
    due(app, page)
    for _ in range(OUTBOX_MAX_ATTEMPTS - 1):
        app.clock.shift(timedelta(seconds=OUTBOX_BACKOFF_CAP))
        app.work("outbox")
    assert [o["state"] for o in app.get("/api/outbox").json["items"]] == ["error"]
    return page.locator("#outboxBtn")


def test_a_failed_send_offers_retry_and_retry_sends(page, app, world):
    button = give_up_on_a_send(page, app, world)
    expect(button).to_have_class(re.compile("has-fail"), timeout=3000)
    button.click()
    fly = page.locator("#outboxFly")
    expect(fly).to_contain_text("Thread colours")
    expect(fly).to_contain_text("recipient refused")
    world.smtp.clear_faults()
    fly.get_by_role("button", name="Retry").click()
    expect(fly).to_contain_text("queued")
    app.work("outbox")
    [sent] = world.smtp.messages
    assert b"Subject: Thread colours" in sent.data
    page.locator("#listTitle").click()                    # the tray stays up while it's open, whatever it holds
    expect(fly).to_be_hidden()
    expect(button).to_be_hidden()                         # a sent message leaves the outbox
    clean(page)


def test_a_change_that_cant_reach_the_server_waits_in_the_tray_and_discard_puts_it_back(page, app, world):
    opened(page)
    receipt = row(page, world, RECEIPT)
    receipt.click()
    expect(page.locator(".rd-subj")).to_be_visible()
    world.server.fail("UID MOVE", user=w.ADA, times=None)
    world.server.fail("UID COPY", user=w.ADA, times=None)
    world.server.drop("SELECT", user=w.ADA, times=None)
    page.keyboard.press("e")
    expect(receipt).to_have_count(0)
    button = page.locator("#outboxBtn")
    expect(button).to_be_visible()                        # the queueing told this tab
    button.click()
    fly = page.locator("#outboxFly")
    expect(fly).to_contain_text("Archive: Your receipt for order 1042")
    expect(fly).to_contain_text("waiting")
    world.server.clear_faults()
    world.server.fail("UID MOVE", user=w.ADA, times=None)
    world.server.fail("UID COPY", user=w.ADA, times=None)
    app.work("commands")
    expect(fly).to_contain_text("stuck")                  # told by the event, with the panel open
    expect(fly).to_contain_text("the server refused it")
    expect(receipt).to_have_count(1)
    world.server.clear_faults()
    fly.get_by_role("button", name="Discard").click()
    until(page, lambda: app.get("/api/pending").json["items"] == [], "the change went")
    expect(receipt).to_have_count(1)
    assert world.where(RECEIPT)["server"][0][1] == "INBOX"
    clean(page)


def test_a_change_the_server_cant_be_asked_to_put_back_says_so_and_waits_still(page, app, world):
    opened(page)
    receipt = row(page, world, RECEIPT)
    receipt.click()
    expect(page.locator(".rd-subj")).to_be_visible()
    world.server.drop_after("UID MOVE", user=w.ADA)       # moved, and the answer never comes
    page.keyboard.press("e")
    expect(receipt).to_have_count(0)
    page.locator("#outboxBtn").click()
    fly = page.locator("#outboxFly")
    expect(fly).to_contain_text("Archive: Your receipt for order 1042")
    world.server.drop("SELECT", user=w.ADA, times=None)
    with page.expect_command("discard_change"):
        fly.get_by_role("button", name="Discard").click()
    expect(page.locator("#toast")).to_have_text(
        "Couldn’t discard it: the change may have reached the server, which couldn’t put it back now")
    expect(fly).to_contain_text("Archive: Your receipt for order 1042")
    assert all("status of 502" in p for p in page.problems), page.problems     # the refusal
    page.problems.clear()
    clean(page)


def test_retry_in_the_tray_sends_the_change_again(page, app, world):
    opened(page)
    receipt = row(page, world, RECEIPT)
    receipt.click()
    expect(page.locator(".rd-subj")).to_be_visible()
    world.server.drop("SELECT", user=w.ADA, times=None)
    page.keyboard.press("e")
    expect(receipt).to_have_count(0)
    button = page.locator("#outboxBtn")
    expect(button).to_be_visible()                        # the click's own try found no server, so the worker has it
    world.server.clear_faults()
    world.server.fail("UID MOVE", user=w.ADA, times=1)
    world.server.fail("UID COPY", user=w.ADA, times=1)
    app.work("commands")
    button.click()
    fly = page.locator("#outboxFly")
    expect(fly).to_contain_text("stuck")
    expect(receipt).to_have_count(1)                      # the refusal gave it back
    assert world.where(RECEIPT)["server"][0][1] == "INBOX"
    fly.get_by_role("button", name="Retry").click()
    expect(fly).to_contain_text("waiting")
    expect(receipt).to_have_count(0)
    app.work("commands")
    until(page, lambda: world.where(RECEIPT)["server"][0][1] == "Archive", "archived on the server")
    page.locator("#listTitle").click()                    # the tray stays up while it's open, whatever it holds
    expect(fly).to_be_hidden()
    expect(button).to_be_hidden()
    clean(page)


# ── recipients and files ────────────────────────────────────────────────

def test_commas_make_chips_and_backspace_takes_the_last_away(page, world):
    opened(page)
    page.keyboard.press("c")
    to(page).press_sequentially("lin@example.test,noor@example.test,")
    expect(page.locator("#cmpTo .cm-chip")).to_have_count(2)
    to(page).press("Backspace")
    expect(page.locator("#cmpTo .cm-chip")).to_have_count(1)
    clean(page)


def test_addresses_you_know_are_offered_as_you_type(page, world):
    opened(page)
    page.keyboard.press("c")
    to(page).press_sequentially("lin", delay=20)
    menu = page.get_by_role("listbox", name="Addresses for To")
    expect(menu).to_be_visible()
    to(page).press("ArrowDown")
    to(page).press("Enter")
    expect(menu).to_have_count(0)
    expect(page.locator("#cmpTo .cm-chip")).to_contain_text("@")
    expect(to(page)).to_have_value("")
    clean(page)


def test_someone_new_is_marked_and_someone_known_isnt(page, world):
    opened(page)
    page.route("**/api/contacts/known", lambda route: route.fulfill(json={"ok": True, "thin": False, "bad": [], "items": {
        "stranger@example.test": {"known": False, "self": False}, "friend@example.test": {"known": True, "self": False}}}))
    page.keyboard.press("c")
    to(page).press_sequentially("stranger@example.test,friend@example.test,")
    chips = page.locator("#cmpTo .cm-chip")
    expect(chips.nth(0)).to_have_class(re.compile(r"\bnew\b"))
    expect(chips.nth(0).get_by_role("button")).to_have_accessible_name("Remove stranger@example.test, new to you")
    expect(chips.nth(1)).not_to_have_class(re.compile(r"\bnew\b"))
    expect(page.locator("#srLive")).to_have_text("New to you: stranger@example.test.")
    clean(page)


def test_a_file_attaches_and_goes_out_with_the_mail(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric order", "The order is attached.")
    with page.expect_file_chooser() as chooser:
        page.locator("#cmpAttachBtn").click()
    chooser.value.set_files({"name": "order.txt", "mimeType": "text/plain", "buffer": b"one bolt of linen"})
    expect(page.locator("#cmpAttach .cmp-att")).to_contain_text("order.txt")
    send_button(page).click()
    let_undo_pass(page)
    due(app, page)
    [sent] = world.smtp.messages
    assert b'filename="order.txt"' in sent.data or b"filename=order.txt" in sent.data
    clean(page)


# ── the AI's words ──────────────────────────────────────────────────────

def test_ai_off_hides_the_ai_in_the_composer(page, world):
    opened(page)
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    page.keyboard.press("r")
    expect(body(page)).to_be_visible()
    expect(page.locator("#cmpAiRow")).to_have_count(0)
    expect(page.locator("#cmpAiDraft")).to_have_count(0)
    clean(page)


def test_ai_drafts_a_reply_in_a_tone_and_says_what_to_say(page, world, ai):
    ai.responder = lambda req: fa.answer({"body": "Thursday works."})
    opened(page)
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    page.keyboard.press("r")
    expect(page.locator("#cmpAiDraft")).to_be_visible()
    page.locator("#cmpAiMore").click()
    page.get_by_role("button", name="Warm").click()
    page.get_by_role("textbox", name="What should it say?").fill("say yes")
    page.locator("#dmGo").click()
    expect(body(page)).to_have_value(re.compile("Thursday works"))
    expect(page.locator("#cmpAiDraft")).to_contain_text("warm")
    clean(page)


def test_a_rewrite_acts_on_the_message_and_undo_puts_it_back(page, world, ai):
    ai.responder = lambda req: fa.answer({"text": "Kindly confirm."})
    opened(page)
    writing(page, LIN, "Fabric order", "confirm pls")
    page.get_by_role("button", name="Formal").click()
    expect(body(page)).to_have_value("Kindly confirm.")
    page.locator("#cmpRwUndo").click()
    expect(body(page)).to_have_value("confirm pls")
    expect(page.locator("#cmpRwUndo")).to_have_count(0)
    clean(page)


def test_at_the_limit_a_rewrite_goes_only_when_you_say_so(page, app, world, ai):
    spent_the_daily_limit(app)
    ai.responder = lambda req: fa.answer({"text": "Over the limit, as asked."})
    opened(page)
    writing(page, LIN, "Fabric order", "confirm pls")
    page.get_by_role("button", name="Formal").click()
    ask = page.get_by_role("alertdialog", name="Today’s AI limit is reached")
    ask.get_by_role("button", name="Not now").click()
    expect(ask).to_be_hidden()
    expect(body(page)).to_have_value("confirm pls")
    assert ai.requests == []
    assert page.problems and all("402" in x for x in page.problems)   # the first answer, as the console logs it
    page.problems.clear()
    page.get_by_role("button", name="Formal").click()
    ask.get_by_role("button", name="Go over the limit").click()
    expect(body(page)).to_have_value("Over the limit, as asked.")
    page.problems.clear()
    clean(page)


def test_a_quick_reply_starts_as_its_line_and_with_ai_off_asks_it_for_nothing(page, world):
    asked = []
    page.on("request", lambda r: asked.append(r.url))
    opened(page)
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    page.get_by_role("button", name="Thanks!").click()
    expect(body(page)).to_have_value(re.compile("^Thanks!"))
    expect(page.get_by_role("heading", name="Reply", exact=True)).to_be_visible()
    page.heard_all_asked()
    assert not [u for u in asked if "/api/ai/draft-reply" in u]     # AI is off: nothing asks it for a version of its own
    expect(body(page)).to_have_value(re.compile("^Thanks!"))
    clean(page)


def test_no_quick_replies_on_a_receipt(page, world):
    opened(page)
    row(page, world, RECEIPT).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    expect(page.locator(".qr-row")).to_have_count(0)
    clean(page)


def lunch_needs_a_reply(app, world):
    """Triaged as needing a reply, as the database keeps it, so written while the server is stopped."""
    import stored as store
    pk = world.pk(LUNCH[1])
    with app.stopped():
        c = store.conn()
        try:
            store.save_summary(c, pk, "Lin confirms lunch on Thursday.", 5, "action-needed", "Reply", "claude-opus-5-5",
                               "2026-11-02T11:00:00+00:00")
            c.commit()
        finally:
            c.close()


def test_a_draft_written_ahead_shows_on_the_reply_button_and_opens_for_review(page, app, world, ai):
    lunch_needs_a_reply(app, world)
    assert app.post("/api/preferences", {"draft_ahead": True}).status == 200
    ai.responder = lambda req: fa.answer({"body": "Written ahead: Thursday works."})
    page.goto(f"/m/{w.ADA}/INBOX?key={world.key(LUNCH[1])}&folder=INBOX&uid={world.uid(LUNCH[1])}")
    expect(page.locator(".rd-subj")).to_be_visible()
    page.clock.run_for(1500)
    ready = page.locator('#reader [data-ca="draftready"]')
    expect(ready).to_be_visible()
    assert ai.requests
    ready.click()
    expect(body(page)).to_have_value(re.compile("^Written ahead: Thursday works"))
    expect(page.locator("#toast")).to_contain_text("review and edit before sending")
    clean(page)


# ── an invitation ───────────────────────────────────────────────────────

def test_a_chosen_undo_window_is_what_the_float_counts_down(page, app, world):
    assert app.post("/api/preferences", {"undo_send_seconds": 30}).status == 200
    opened(page)
    compose(page, LIN, "Fabric order", "Hi Lin, the linen came in.")
    expect(page.locator("#sendFloat")).to_contain_text("Sending in 30s")
    page.clock.run_for(5_000)
    expect(page.locator("#sendFloat")).to_contain_text("Sending in 25s")
    clean(page)


def test_a_new_send_counts_what_preferences_says_now_though_the_page_loaded_before(page, app, world):
    opened(page)
    assert app.post("/api/preferences", {"undo_send_seconds": 7}).status == 200
    compose(page, LIN, "Fabric order", "Hi Lin, the linen came in.")
    expect(page.locator("#sendFloat")).to_contain_text("Sending in 7s")
    clean(page)


def weekly_invite():
    """The corpus's invite as a series: every Tuesday at 14:00 in Berlin since 13 October, so on 2 November (the world's
    frozen time) its next is Tuesday 3 November, 13:00 UTC."""
    data = w.variant(INVITE, Message_ID="<weekly.review@studio.example.test>", Subject="Weekly design review")
    for was, now in [(b"Standard Time:20261103T", b"Standard Time:20261013T"), (b"en-US:Design review", b"en-US:Weekly design review"),
                     (b"000000review\n", b"000000weekly\nRRULE:FREQ=WEEKLY;BYDAY=TU\n")]:
        assert was in data, was
        data = data.replace(was, now)
    return data


def test_a_weekly_invites_card_says_its_next_time_as_today_and_next_lists_it(page, world):
    world.deliver(w.ADA, "INBOX", weekly_invite())
    opened(page)
    page.locator("#rows .row").filter(has_text="Weekly design review").click()
    when = page.locator(".invite-card .inv-line").first
    expect(when).to_contain_text("Tue, Nov 3, 1:00 pm – 2:00 pm")     # the page's clock, in the browser's zone (UTC)
    expect(when).not_to_contain_text("Oct 13")                        # never the series' first
    clean(page)


def test_rsvp_goes_out_after_its_ten_seconds_and_undo_stops_it(page, app, world):
    opened(page)
    row(page, world, INVITE).click()
    card = page.locator(".invite-card")
    expect(card).to_be_visible()
    card.get_by_role("button", name="Accept").click()
    expect(card).to_contain_text("Accepted")
    float_ = page.locator("#sendFloat")
    expect(float_).to_contain_text("Sending in")
    float_.get_by_role("button", name="Undo").click()
    expect(page.locator("#toast")).to_contain_text("RSVP not sent")
    until(page, lambda: app.get("/api/outbox").json["items"] == [], "the row went")
    due(app, page)
    assert world.smtp.messages == []
    clean(page)


# ── accessibility ───────────────────────────────────────────────────────

def test_axe_finds_nothing_in_the_composer_with_its_check_and_its_menu_open(page, world, ai, every_theme):
    from axe_playwright_python.sync_playwright import Axe

    def findings():
        found = Axe().run(page.pw, options={"resultTypes": ["violations"], "iframes": False}).response
        return {v["id"]: len(v["nodes"]) for v in found["violations"]}

    opened(page)
    row(page, world, LUNCH[1]).click()
    expect(page.locator(".rd-subj")).to_be_visible()
    page.keyboard.press("a")
    expect(page.locator("#reader #composeModal")).to_be_visible()
    assert findings() == {}
    page.get_by_role("button", name="Pop out").click()
    expect(page.get_by_role("dialog", name="Reply all")).to_be_visible()
    assert findings() == {}
    subject(page).fill("")
    send_button(page).click()
    expect(page.locator("#cmpGuard")).to_be_visible()
    assert findings() == {}
    page.keyboard.press("Escape")
    clean(page)


PASTE_INTO = """(el, text) => { const data = new DataTransfer(); data.setData("text/plain", text);
  el.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: data })); }"""


def test_a_pasted_link_goes_in_without_its_tracking(page, world):
    opened(page)
    page.keyboard.press("c")
    box = body(page)
    box.fill("Read this: ")
    box.press("End")
    box.evaluate(PASTE_INTO, "https://shop.example.test/a?id=7&utm_source=news and "
                             "https://www.google.com/url?q=https%3A%2F%2Freal.example.test%2Fb%3Ffbclid%3Dx&sa=D")
    expect(box).to_have_value("Read this: https://shop.example.test/a?id=7 and https://real.example.test/b")
    clean(page)


def test_a_paste_with_nothing_to_clean_is_left_to_the_browser(page, world):
    opened(page)
    page.keyboard.press("c")
    box = body(page)
    box.fill("x")
    box.press("End")
    untouched = box.evaluate("""(el) => { const data = new DataTransfer(); data.setData("text/plain", "plain words");
      const e = new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: data });
      el.dispatchEvent(e); return !e.defaultPrevented; }""")
    assert untouched
    expect(box).to_have_value("x")                       # a script's event inserts nothing by itself: the browser's paste would
    clean(page)


# ── Markdown ─────────────────────────────────────────────────────────────

def mode(page, name):
    return page.get_by_role("button", name=name, exact=True)


def test_preview_shows_the_markdown_in_a_frame_with_nothing_allowed_and_write_goes_back(page, app, world):
    opened(page)
    writing(page, LIN, "Notes", "**Bold** and <script>no</script>")
    mode(page, "Preview").click()
    frame = page.locator("#cmpPreview iframe")
    expect(frame).to_have_attribute("sandbox", "")
    expect(frame).to_have_attribute("srcdoc", re.compile("<strong>Bold</strong> and &lt;script&gt;"))
    expect(body(page)).to_be_hidden()
    expect(page.locator("#cmpPreview")).not_to_contain_text("plain text")
    mode(page, "Write").click()
    expect(body(page)).to_be_visible()
    expect(body(page)).to_have_value("**Bold** and <script>no</script>")
    expect(body(page)).to_be_focused()
    clean(page)


def test_preview_says_so_when_it_goes_as_plain_text(page, app, world):
    opened(page)
    writing(page, LIN, "Notes", "Just words")
    mode(page, "Preview").click()
    expect(page.locator("#cmpPreview")).to_contain_text("plain text")
    expect(page.locator("#cmpPreview iframe")).to_have_attribute("srcdoc", re.compile("Just words"))
    clean(page)


PNG_1PX = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")


def picture_file(name="chart.png", mime="image/png"):
    return {"name": name, "mimeType": mime, "buffer": PNG_1PX}


def test_a_picture_goes_into_the_text_shows_in_the_preview_and_goes_out_inline(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric picture", "Here it is")
    body(page).press("End")
    page.locator("#cmpPicture").set_input_files(picture_file())
    expect(body(page)).to_have_value(re.compile(r"^Here it is!\[chart\.png\]\(cid:\w+\)$"))
    expect(page.locator(".cmp-att")).to_contain_text("chart.png")
    expect(page.locator(".cmp-att")).to_contain_text("in the text")
    mode(page, "Preview").click()
    frame = page.locator("#cmpPreview iframe")
    expect(frame).to_have_attribute("srcdoc", re.compile("data:image/png;base64,iVBOR"))
    assert page.problems == [] and page.blocked == []    # the frame's policy lets a picture's data in, and nothing else
    send_button(page).click()
    let_undo_pass(page)
    due(app, page)
    [sent] = world.smtp.messages
    m = email.message_from_bytes(sent.data, policy=email.policy.default)
    assert m.get_content_type() == "multipart/alternative"
    related = m.get_payload(1)
    assert related.get_content_type() == "multipart/related"
    html, img = related.iter_parts()
    assert img.get_content() == PNG_1PX and img.get_content_disposition() == "inline"
    assert f'src="cid:{img["Content-ID"][1:-1]}"' in html.get_content()
    assert m.get_body(preferencelist=("plain",)).get_content().strip() == "Here it is[chart.png]"
    clean(page)


def test_a_chip_taken_off_takes_its_picture_out_of_the_text(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric picture", "")
    page.locator("#cmpPicture").set_input_files(picture_file())
    expect(body(page)).to_have_value(re.compile("cid:"))
    page.get_by_role("button", name="Remove chart.png").click()
    expect(body(page)).to_have_value("")
    expect(page.locator(".cmp-att")).to_have_count(0)
    clean(page)


def test_a_picture_pasted_goes_into_the_text(page, app, world):
    opened(page)
    writing(page, LIN, "Paste", "")
    page.evaluate("""() => { const el = document.querySelector("#cmpBody"), data = new DataTransfer();
      data.items.add(new File([new Uint8Array([137, 80])], "pasted.png", { type: "image/png" }));
      el.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: data })); }""")
    expect(body(page)).to_have_value(re.compile("pasted.png"))
    clean(page)


def is_selected(page, text):
    read = "() => { const b = document.querySelector('#cmpBody'); return b.value.slice(b.selectionStart, b.selectionEnd); }"
    until(page, lambda: page.evaluate(read) == text, f"{text} isn't selected")


def keep_snippet(page, name, text):
    page.locator("#snTrigger").fill(name)
    page.locator("#snText").fill(text)
    page.locator("#snSave").click()
    expect(page.locator("#snippetsMenu .sn-row", has_text=f";{name}")).to_be_visible()


def test_a_snippet_kept_comes_in_by_its_name_and_tab_goes_through_its_placeholders(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric", "")
    page.locator("#cmpSnippetsBtn").click()
    expect(page.locator(".sn-empty")).to_be_visible()
    keep_snippet(page, "Note", "Hi {{name}}, see {{what}}.")
    page.keyboard.press("Escape")
    expect(page.locator("#snippetsMenu")).to_have_count(0)
    body(page).click()
    body(page).press_sequentially(";not")
    expect(page.locator("#cmpOffer")).to_have_text("Tab brings in ;note")
    body(page).press("ArrowLeft")
    body(page).press("ArrowLeft")
    body(page).press("ArrowLeft")
    body(page).press("ArrowLeft")
    expect(page.locator("#cmpOffer")).to_have_text("")                # the cursor has left the word
    body(page).press("End")
    expect(page.locator("#cmpOffer")).to_have_text("Tab brings in ;note")
    body(page).press("Tab")
    expect(body(page)).to_have_value("Hi {{name}}, see {{what}}.")
    expect(body(page)).to_be_focused()
    is_selected(page, "{{name}}")
    expect(page.locator("#cmpOffer")).to_have_text("")
    page.keyboard.type("Lin")
    expect(body(page)).to_have_value("Hi Lin, see {{what}}.")
    body(page).press("Tab")
    is_selected(page, "{{what}}")
    page.keyboard.type("the plan")
    expect(body(page)).to_have_value("Hi Lin, see the plan.")
    body(page).press("Tab")
    expect(body(page)).not_to_be_focused()                            # past the last, it moves on
    clean(page)


def test_tab_in_a_message_with_no_snippet_moves_on(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric", "hello {{there}}")
    body(page).press("Tab")
    expect(body(page)).not_to_be_focused()
    expect(body(page)).to_have_value("hello {{there}}")
    clean(page)


def test_a_snippet_picked_from_the_list_goes_in_where_the_cursor_was_and_one_can_go(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric", "ab")
    body(page).press("Home")
    body(page).press("ArrowRight")
    page.locator("#cmpSnippetsBtn").click()
    keep_snippet(page, "x", "-kept-")
    keep_snippet(page, "y", "other")
    page.locator(".sn-use", has_text=";x").click()
    expect(body(page)).to_have_value("a-kept-b")
    expect(body(page)).to_be_focused()
    page.locator("#cmpSnippetsBtn").click()
    page.get_by_role("button", name="Delete ;y").click()
    expect(page.locator(".sn-row")).to_have_count(1)
    page.keyboard.press("Escape")                                     # the list closes, and only the list
    expect(page.locator("#snippetsMenu")).to_have_count(0)
    expect(body(page)).to_be_visible()
    page.locator("#cmpSnippetsBtn").click()
    page.get_by_role("button", name="Edit ;x").click()
    expect(page.locator("#snText")).to_have_value("-kept-")
    expect(page.locator("#snTrigger")).to_have_value("x")
    clean(page)


def test_what_is_selected_is_offered_as_a_snippet_and_saving_takes_a_key_and_sends_nothing(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric", "Kept words")
    body(page).press("ControlOrMeta+a")
    page.locator("#cmpSnippetsBtn").click()
    expect(page.locator("#snText")).to_have_value("Kept words")
    expect(page.locator("#snSave")).to_be_disabled()
    page.locator("#snTrigger").fill("kept")
    page.locator("#snTrigger").press("Enter")
    expect(page.locator(".sn-row")).to_have_count(1)
    page.locator("#snTrigger").fill("two")
    page.locator("#snText").fill("Second")
    page.locator("#snText").press("ControlOrMeta+Enter")
    expect(page.locator(".sn-row")).to_have_count(2)
    expect(body(page)).to_be_visible()                                # still writing: that was no send
    assert world.smtp.messages == []
    clean(page)


def test_saving_a_snippet_it_cant_keep_says_why_and_keeps_the_form(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric", "")
    page.locator("#cmpSnippetsBtn").click()
    page.locator("#snTrigger").fill("two words")
    page.locator("#snText").fill("Words I would rather not type again")
    page.locator("#snSave").click()
    expect(page.locator("#toast")).to_contain_text("a trigger is up to 32 letters")
    expect(page.locator("#snText")).to_have_value("Words I would rather not type again")
    page.problems.clear()                                             # the 400 above, in the console
    clean(page)


def test_a_markdown_message_goes_out_as_text_and_html_and_reopens_as_typed(page, app, world):
    opened(page)
    writing(page, LIN, "Fabric notes", "**Linen** came in")
    mode(page, "Preview").click()
    expect(page.locator("#cmpPreview iframe")).to_have_attribute("srcdoc", re.compile("<strong>Linen</strong>"))
    send_button(page).click()
    let_undo_pass(page)
    due(app, page)
    [sent] = world.smtp.messages
    m = email.message_from_bytes(sent.data, policy=email.policy.default)
    assert m.get_content_type() == "multipart/alternative"
    assert m.get_body(preferencelist=("plain",)).get_content().strip() == "**Linen** came in"
    assert "<strong>Linen</strong>" in m.get_body(preferencelist=("html",)).get_content()
    clean(page)

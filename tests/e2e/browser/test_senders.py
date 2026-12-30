"""The Screener and the contact card: deciding on a sender, and who a sender is."""
import re
from urllib.parse import urlencode

import pytest
from axe_playwright_python.sync_playwright import Axe
from playwright.sync_api import expect

from fakes import anthropic_api as fa
from fixtures import world as w

pytestmark = pytest.mark.browser

RECEIPT = "ada-inbox-05-receipt.eml"
THIMBLE = "orders@thimble.example.test"


# Axe judges contrast as it finds it, so fade-ins must end first. A looping animation never ends: waiting for one hangs
# for good, since evaluate has no timeout.
FADES_DONE = """Promise.all(document.getAnimations()
    .filter(a => a.effect.getComputedTiming().iterations !== Infinity)
    .map(a => a.finished.catch(() => null)))"""


def clean(page):
    assert page.problems == [], page.problems
    assert page.blocked == [], page.blocked


def until(page, check, what):
    for _ in range(100):
        if check():
            return
        page.wait_for_timeout(50)
    assert check(), what


def screener(page):
    page.goto(f"/m/{w.ADA}/INBOX")
    page.locator('a.frow[data-folder="__screener__"]').click()
    expect(page.locator(".scr-row").first).to_be_visible()
    return page


def rules_now(app):
    return app.get("/api/rules").json["rules"]


def test_the_rail_counts_senders_to_screen_and_the_list_names_them(page, world):
    screener(page)
    n = page.locator(".scr-row").count()
    expect(page.locator('a.frow[data-folder="__screener__"] .unread')).to_have_text(str(n))
    expect(page.locator("#listTitle")).to_have_text("Screener")
    expect(page.locator("#count")).to_have_text(f"{n} to screen")
    expect(page.locator(f'.scr-row[data-scr="{THIMBLE}"] .scr-ad')).to_contain_text(THIMBLE)
    clean(page)


def test_the_ai_suggests_on_a_click_and_only_a_click_on_a_row_decides(page, app, world, ai):
    screener(page)
    assert ai.requests == []
    before = rules_now(app)
    first = page.locator(".scr-row").first
    addr = first.get_attribute("data-scr")
    page.get_by_role("button", name=re.compile("Suggest")).click()
    expect(first.locator(".scr-hint")).to_contain_text("Let in? stub why")
    expect(first.locator(".scr-allow")).to_have_class(re.compile("suggested"))
    assert (rules_now(app), len(ai.requests)) == (before, 1)
    expect(page.locator(".scr-bar")).to_contain_text("for 1 of these")
    first.locator(".scr-allow").click()
    expect(page.locator(f'.scr-row[data-scr="{addr}"]')).to_have_count(0)
    until(page, lambda: addr in rules_now(app)["keep_senders"], "the click wrote the rule")
    clean(page)


def test_allowing_a_sender_keeps_them_and_takes_them_off_the_list(page, app, world):
    screener(page)
    n = page.locator(".scr-row").count()
    page.locator(f'.scr-row[data-scr="{THIMBLE}"]').get_by_role("button", name="Let in").click()
    expect(page.locator(f'.scr-row[data-scr="{THIMBLE}"]')).to_have_count(0)
    expect(page.locator("#toast")).to_contain_text("Let in Thimble & Co")
    assert THIMBLE in rules_now(app)["keep_senders"]
    expect(page.locator("#count")).to_have_text(f"{n - 1} to screen")
    expect(page.locator('a.frow[data-folder="__screener__"] .unread')).to_have_text(str(n - 1))
    clean(page)


def test_screening_out_blocks_the_sender(page, app, world):
    screener(page)
    page.locator(f'.scr-row[data-scr="{THIMBLE}"]').get_by_role("button", name="Screen out").click()
    expect(page.locator(f'.scr-row[data-scr="{THIMBLE}"]')).to_have_count(0)
    expect(page.locator("#toast")).to_contain_text("Screened out Thimble & Co")
    assert THIMBLE in rules_now(app)["block_senders"]
    clean(page)


CONFIRM = "ada-inbox-02-lunch-confirm.eml"


def judge(app, world, *verdicts):
    """What triage said of just these messages. They are stored while the server is stopped, since a triage pass would
    say something of every message."""
    import stored as store
    with app.stopped():
        c = store.conn()
        try:
            for name, importance, category, action in verdicts:
                store.save_summary(c, world.pk(name), "A summary.", importance, category, action, "claude-opus-5-5",
                                   "2026-11-02T11:00:00+00:00")
            c.commit()
        finally:
            c.close()


def test_screening_out_takes_their_mail_out_of_needs_you_as_out_of_the_brief_until_the_rule_goes(page, app, world):
    judge(app, world, (RECEIPT, 4, "finance", "Check the total"), (CONFIRM, 5, "action-needed", "Reply"))
    page.goto(f"/m/{w.ADA}/INBOX")
    needs = page.get_by_role("tab", name=re.compile("^Needs you")).locator(".n")
    brief = page.locator("[data-brief-row] small")
    receipt = page.locator(f'#rows .row[data-key="{world.key(RECEIPT)}"]')
    expect(needs).to_have_text("2")
    expect(brief).to_have_text("2 need you")
    expect(receipt).to_have_count(1)
    page.locator('a.frow[data-folder="__screener__"]').click()
    page.locator(f'.scr-row[data-scr="{THIMBLE}"]').get_by_role("button", name="Screen out").click()
    expect(page.locator("#toast")).to_contain_text("Screened out Thimble & Co")
    page.locator('#folderrail .frow[data-folder="INBOX"]').click()
    expect(needs).to_have_text("1")
    expect(brief).to_have_text("1 needs you")
    expect(receipt).to_have_count(0)
    # Still in the Inbox, read as blocked as their next message will be, for a sweep to file.
    page.get_by_role("tab", name=re.compile("^Everything")).click()
    expect(receipt.locator(".jb")).to_have_text("blocked")
    # The rule taken back in Curate, it needs you again.
    page.locator("#statusBtn").click()
    page.get_by_role("button", name=re.compile("^Curate")).click()
    page.locator(f'#blockList [data-token="{THIMBLE}"]').click()
    expect(page.locator(f'#blockList [data-token="{THIMBLE}"]')).to_have_count(0)
    page.keyboard.press("Escape")
    expect(needs).to_have_text("2")
    expect(brief).to_have_text("2 need you")
    expect(receipt.locator(".jb")).to_have_count(0)
    clean(page)


def test_a_refused_decision_brings_the_sender_back(page, world):
    screener(page)
    page.pw.route("**/api/rules", lambda route: route.fulfill(status=500, body="{}") if route.request.method == "POST" else route.continue_())
    page.locator(f'.scr-row[data-scr="{THIMBLE}"]').get_by_role("button", name="Let in").click()
    expect(page.locator("#toast")).to_have_text("Couldn’t apply")
    expect(page.locator(f'.scr-row[data-scr="{THIMBLE}"]')).to_have_count(1)
    assert all("500" in x for x in page.problems), page.problems
    page.problems.clear()
    clean(page)


def test_the_last_decision_leaves_the_all_clear(page, world):
    page.pw.route(re.compile(r"/api/screener\?"), lambda route: route.fulfill(json={"ok": True, "account": w.ADA, "items": [], "total": 0}))
    page.goto(f"/m/{w.ADA}/__screener__")
    expect(page.locator(".ac-h")).to_have_text("Screener clear")
    expect(page.locator(".ac-b")).to_have_text("Every sender in this inbox has been let in or screened out.")
    expect(page.locator('a.frow[data-folder="__screener__"]')).to_have_count(0)
    clean(page)


def opened_receipt(page, world):
    page.goto(f"/m/{w.ADA}/INBOX?key={world.key(RECEIPT)}&folder=INBOX&uid={world.uid(RECEIPT)}")
    expect(page.locator(".rd-subj")).to_have_text("Your receipt for order 1042")
    return page


def test_summarizing_a_sender_waits_for_the_click_and_shows_what_came_back(page, world, ai):
    opened_receipt(page, world)
    page.locator("button.rd-sender").click()
    card = page.get_by_role("dialog", name="About this sender")
    button = card.get_by_role("button", name="Summarize this sender")
    expect(button).to_be_visible()
    asked = lambda: [r for r in ai.requests if "what one sender has been writing" in r.prompt]
    assert asked() == []
    ai.queue(fa.answer({"summary": "A shop you buy thread from.", "topics": ["orders"], "open": "Confirm the address."}))
    button.click()
    expect(card.locator(".cc-sum p").first).to_have_text("A shop you buy thread from.")
    expect(card.locator(".cc-topics")).to_have_text("orders")
    expect(card.locator(".cc-open")).to_contain_text("Confirm the address.")
    expect(button).to_have_count(0)
    assert len(asked()) == 1
    clean(page)


def test_with_ai_off_a_sender_summary_says_so(page, app, world):
    assert app.post("/api/preferences", {"ai_enabled": True}).status == 200     # AI mode on, with no key: off for want of one
    opened_receipt(page, world)
    page.locator("button.rd-sender").click()
    card = page.get_by_role("dialog", name="About this sender")
    card.get_by_role("button", name="Summarize this sender").click()
    expect(card.locator(".cc-sum")).to_contain_text("AI is off: there’s no key for Claude.")
    expect(card.get_by_role("button", name="Summarize this sender")).to_have_count(0)
    card.get_by_role("button", name="Set up AI in Settings").click()
    expect(card).to_have_count(0)
    expect(page.get_by_role("dialog", name="Settings", exact=True)).to_be_visible()


def test_the_sender_opens_a_card_that_says_who_they_are(page, world):
    opened_receipt(page, world)
    sender = page.locator("button.rd-sender")
    sender.click()
    card = page.get_by_role("dialog", name="About this sender")
    expect(card.locator(".cc-name")).to_have_text("Thimble & Co")
    expect(card.locator(".cc-addr")).to_have_text(THIMBLE)
    expect(card.locator(".cc-stats")).to_contain_text("email")
    expect(card.get_by_role("button", name="Compose")).to_be_visible()
    page.keyboard.press("Escape")
    expect(card).to_have_count(0)
    expect(sender).to_be_focused()
    expect(page.locator(".rd-subj")).to_be_visible()
    clean(page)


def test_a_thread_on_the_card_opens_it_and_the_card_closes(page, world):
    world.deliver(w.ADA, "INBOX", w.variant(RECEIPT, Message_ID="<order-1043@thimble.example.test>", Subject="Your next receipt", Date="Fri, 30 Oct 2026 11:05:00 +0000"))
    opened_receipt(page, world)
    page.locator("button.rd-sender").click()
    page.locator(".cc-thread", has_text="Your next receipt").click()
    expect(page.locator(".contact-card")).to_have_count(0)
    expect(page.locator(".rd-subj")).to_have_text(re.compile(r"^Your next receipt\s+1 message$"))
    clean(page)


def test_from_this_sender_searches_for_them(page, world):
    opened_receipt(page, world)
    page.locator("button.rd-sender").click()
    page.get_by_role("button", name="From this sender").click()
    page.expect_where(r"/search\?q=from%3A")
    expect(page.get_by_role("option").first).to_contain_text("Thimble")
    clean(page)


def test_compose_from_the_card_starts_a_message_to_them(page, world):
    opened_receipt(page, world)
    page.locator("button.rd-sender").click()
    page.get_by_role("dialog", name="About this sender").get_by_role("button", name="Compose").click()
    expect(page.locator("#cmpTo .cm-chip").first).to_contain_text(THIMBLE)
    clean(page)


def test_a_card_that_cannot_load_says_so(page, world):
    page.pw.route(re.compile(r"/api/contact\?"), lambda route: route.fulfill(status=500, body="{}"))
    opened_receipt(page, world)
    page.locator("button.rd-sender").click()
    expect(page.locator(".cc-load")).to_have_text("Couldn’t load this sender.")
    assert all("500" in x for x in page.problems), page.problems
    page.problems.clear()
    clean(page)


def with_headers(subject, extra):
    """One more receipt from the same sender, with these header lines added."""
    raw = w.variant(RECEIPT, Message_ID=f"<{subject.replace(' ', '-')}@thimble.example.test>", Subject=subject, Date="Fri, 30 Oct 2026 11:05:00 +0000")
    head, sep, body = raw.partition(b"\n\n")
    return head + b"".join(f"\n{line}".encode() for line in extra) + sep + body


def opened_mail(page, world, subject, reply_to):
    world.deliver(w.ADA, "INBOX", with_headers(subject, [f"Reply-To: {reply_to}"]))
    page.goto(f"/m/{w.ADA}/INBOX")
    page.locator("#tab-all").click()
    page.locator("#rows .row[data-key]").filter(has_text=subject).click()
    expect(page.locator(".rd-subj")).to_contain_text(subject)
    return page


def test_the_reader_says_who_a_sender_is_without_asking_again(page, world):
    asked = []
    page.pw.on("request", lambda r: asked.append(r.url) if "/api/contact?" in r.url else None)
    opened_receipt(page, world)
    expect(page.locator(".rd-from .av")).to_have_text("TC")
    expect(page.locator(".rd-from .rd-to")).to_contain_text("orders@thimble.example.test · to you")
    expect(page.locator(".rd-extbar .ext")).to_have_text(re.compile(r"^\s*(External · )?thimble\.example\.test( · \d+ messages, the first .+ ago)?$"))
    assert asked == []
    clean(page)


@pytest.mark.parametrize("says, place, warned", [("confirmed", "Internal", False), ("unconfirmed", "External", True)])
def test_mail_from_your_own_domain_is_internal_once_confirmed_and_warned_of_until_then(page, app, world, says, place, warned):
    # Only a webmail install's server says which (tests/api/test_http_people_mail.py), so the answer is given here.
    answer = app.get("/api/message/body?" + urlencode(world.copy(RECEIPT))).json
    page.pw.route("**/api/message/body?*", lambda route: route.fulfill(json={**answer, "own_domain": says}))
    opened_receipt(page, world)
    expect(page.locator(".rd-extbar .ext")).to_have_text(re.compile(rf"^\s*{place} · thimble\.example\.test$"))
    warning = page.locator(".rd-replyto")
    expect(warning).to_have_count(int(warned))
    if warned:
        expect(warning).to_contain_text("your mail server couldn’t confirm it")
    clean(page)


def test_a_reply_to_at_another_organisation_warns_outside_the_mail(page, world):
    opened_mail(page, world, "Wire the deposit", reply_to="Accounts <accounts@elsewhere.test>")
    note = page.locator(".rd-replyto")
    expect(note).to_have_text("Replies go to accounts@elsewhere.test, not to the sender, orders@thimble.example.test.")
    expect(page.frame_locator(".rd-iframe").locator("body")).not_to_contain_text("Replies go to")
    clean(page)


def test_a_reply_to_inside_the_senders_organisation_says_nothing(page, world):
    opened_mail(page, world, "Your delivery", reply_to="help@support.thimble.example.test")
    expect(page.locator(".rd-iframe")).to_be_visible()
    expect(page.locator(".rd-replyto")).to_have_count(0)
    clean(page)


def test_a_conversation_warns_of_a_reply_to_too(page, world):
    first = "<order-1042@thimble.example.test>"
    world.deliver(w.ADA, "INBOX", with_headers("Re: Your receipt for order 1042", ["Reply-To: accounts@elsewhere.test", f"In-Reply-To: {first}", f"References: {first}"]))
    page.goto(f"/m/{w.ADA}/INBOX")
    page.locator("#tab-all").click()
    page.locator("#rows .row[data-key]").filter(has=page.locator(".thr-count")).filter(has_text="Your receipt").click()
    expect(page.locator(".tmsg.open .rd-replyto")).to_contain_text("accounts@elsewhere.test")
    clean(page)


def test_the_screener_has_the_whole_window_and_shows_a_senders_mail_before_you_decide(page, world):
    screener(page)
    room, rail = page.locator("#list").bounding_box(), page.locator("#rail").bounding_box()
    assert room["x"] + room["width"] > page.pw.viewport_size["width"] - 20 and room["x"] > rail["x"]
    expect(page.locator("#reader")).to_be_hidden()
    page.locator(f'.scr-row[data-scr="{THIMBLE}"]').get_by_role("button", name="Their mail").click()
    expect(page.locator("#rows .row[data-key]")).to_have_count(1)
    expect(page.locator("#rows")).to_contain_text("Your receipt for order 1042")
    page.pw.go_back()
    expect(page.locator(f'.scr-row[data-scr="{THIMBLE}"]')).to_be_visible()      # nothing was decided by looking
    clean(page)


def test_the_screener_and_the_card_pass_axe(page, world, every_theme):
    found = lambda: [(v["id"], [n["html"][:90] for n in v["nodes"]]) for v in Axe().run(page.pw, options={"iframes": False}).response["violations"]]
    screener(page)
    page.pw.evaluate(FADES_DONE)
    assert found() == []
    opened_receipt(page, world)
    page.locator("button.rd-sender").click()
    expect(page.locator(".cc-name")).to_be_visible()
    page.pw.evaluate(FADES_DONE)
    assert found() == []
    page.keyboard.press("Escape")
    expect(page.locator(".contact-card")).to_have_count(0)
    opened_mail(page, world, "Wire the deposit", reply_to="accounts@elsewhere.test")
    expect(page.locator(".rd-replyto")).to_be_visible()
    page.pw.evaluate(FADES_DONE)
    assert found() == []
    clean(page)

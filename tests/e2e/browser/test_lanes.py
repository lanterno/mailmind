"""Feed and Paper Trail: two built-in views that read as a river and as a ledger."""

import pytest
from axe_playwright_python.sync_playwright import Axe
from playwright.sync_api import expect

from fixtures import world as w

pytestmark = pytest.mark.browser

NEWS = "ada-inbox-03-newsletter.eml"
RECEIPT = "ada-inbox-05-receipt.eml"
PROMO = "20% off all yarn this weekend"        # a newsletter the world keeps in Ada's Trash: a lane leaves it out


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


def another_issue(world):
    """One more newsletter in Ada's Inbox, so the river holds two whatever sits in the Trash."""
    world.deliver(w.ADA, "INBOX", w.variant(NEWS, Message_ID="<issue-219@loom.example.test>",
                                            Subject="Next week: a shawl in three colours"))


def lane(page, view):
    page.goto(f"/m/{w.ADA}/INBOX")
    page.locator(f'a.frow[data-view="__lane_{view}__"]').click()
    page.expect_where(f"lane={view}")
    return page


def test_the_feed_reads_as_a_river_and_a_reload_keeps_it(page, world):
    another_issue(world)
    lane(page, "feed")
    expect(page.locator(".feed-river .fr-card")).to_have_count(2)
    expect(page.locator(".fr-card", has_text=PROMO)).to_have_count(0)
    card = page.locator(".fr-card", has_text="five new patterns")
    expect(card.locator(".fr-pub")).to_have_text("The Weekly Loom")
    expect(card.locator(".fr-head")).to_have_text("This week: five new patterns")
    expect(page.locator("#listTitle")).to_have_text("Feed")
    expect(page.locator("#count")).to_have_text("2 newsletters")
    expect(page.locator("#clientCtx")).to_contain_text("a calm reading river")
    page.reload()
    expect(page.locator(".feed-river .fr-card")).to_have_count(2)
    expect(page.locator("#listTitle")).to_have_text("Feed")
    clean(page)


@pytest.mark.parametrize("view,row", [("feed", ".fr-card"), ("papertrail", ".pt-row")])
@pytest.mark.parametrize("width", [1000, 1440])
def test_a_lane_has_the_whole_window_until_a_message_of_it_is_opened(page, world, view, row, width):
    page.pw.set_viewport_size({"width": 1440, "height": 900})
    lane(page, view)
    page.pw.set_viewport_size({"width": width, "height": 900})     # under 1100 the rail is a drawer, and the lane starts at the edge
    expect(page.locator(row).first).to_be_visible()
    wide = page.locator("#list").bounding_box()
    assert wide["x"] + wide["width"] > width - 20 and wide["x"] < 100
    expect(page.locator("#reader")).to_be_hidden()
    page.locator(row).first.click()
    expect(page.locator("#reader .rd-subj")).to_be_visible()
    assert page.locator("#list").bounding_box()["width"] < width / 2
    page.keyboard.press("Escape")
    expect(page.locator("#reader")).to_be_hidden()
    assert page.locator("#list").bounding_box() == wide
    clean(page)


def test_on_a_phone_a_lane_has_the_screen_to_itself(page, world):
    lane(page, "papertrail")
    page.pw.set_viewport_size({"width": 390, "height": 844})       # its place in the rail is in a drawer there
    expect(page.locator(".pt-row").first).to_be_visible()
    expect(page.locator("#reader")).to_be_hidden()               # no pane beneath it to say nothing is open
    room = page.locator("#list").bounding_box()
    assert room["width"] == 390 and room["y"] + room["height"] > 840
    page.locator(".pt-row").first.click()
    expect(page.locator("#reader .rd-subj")).to_be_visible()
    expect(page.locator("#list")).to_be_hidden()
    clean(page)


def test_a_card_opens_and_says_so(page, world):
    lane(page, "feed")
    page.get_by_role("button", name="This week: five new patterns", exact=True).click()
    expect(page.locator(".rd-subj")).to_have_text("This week: five new patterns")
    expect(page.locator(".fr-card.reading")).to_have_count(1)
    clean(page)


def test_archiving_a_card_files_it_and_undo_brings_it_back(page, world):
    """It leaves at once, and stays away once the server has it in the Archive. What Undo brings back is the Inbox's copy."""
    another_issue(world)
    lane(page, "feed")
    card = page.locator(".fr-card", has_text="five new patterns")
    world.server.hold("UID MOVE", user=w.ADA)
    page.get_by_role("button", name="Archive “This week: five new patterns”").click()
    expect(card).to_have_count(0)
    expect(page.locator("#count")).to_have_text("1 newsletter")
    expect(page.locator("#ufUndo")).to_be_visible()
    world.server.let_go()
    until(page, lambda: world.where(NEWS)["server"][0][1] != "INBOX", "it left the Inbox")
    page.reload()
    expect(page.locator(".fr-card")).to_have_count(1)
    expect(card).to_have_count(0)
    page.keyboard.press("z")                     # whether the offer still stands or has run out by now
    until(page, lambda: world.where(NEWS)["server"][0][1] == "INBOX", "it came back")
    expect(page.locator('.fr-card[data-folder="INBOX"]', has_text="five new patterns")).to_have_count(1)
    clean(page)


def test_an_empty_feed_says_so(page, world):
    # A lane is a search held as a view: this one finds nothing.
    empty = {"view": 1, "sync": "done", "batch": {"total": 0, "held_first": 0, "held_count": 0, "ranges": []}}
    page.pw.route("**/api/view/open", lambda route: route.fulfill(json=empty)
                  if route.request.post_data_json["list"]["kind"] == "search" else route.continue_())
    lane(page, "feed")
    expect(page.locator(".nores")).to_have_text("Your Feed is clear — no newsletters waiting.")
    expect(page.locator("#count")).to_have_text("0 newsletters")
    clean(page)


def test_the_paper_trail_is_a_ledger_by_month_with_a_subtotal(page, world):
    world.deliver(w.ADA, "INBOX", w.variant(RECEIPT, Message_ID="<order-1043@thimble.example.test>", Subject="Your receipt: $12.50 paid", Date="Fri, 30 Oct 2026 11:05:00 +0000"))
    world.deliver(w.ADA, "INBOX", w.variant(RECEIPT, Message_ID="<order-1044@thimble.example.test>", Subject="Refund of $2.50 for order 1043", Date="Sat, 31 Oct 2026 11:05:00 +0000"))
    world.deliver(w.ADA, "INBOX", w.variant(RECEIPT, Message_ID="<order-0901@thimble.example.test>", Subject="Your receipt: €30.00 paid", Date="Wed, 30 Sep 2026 11:05:00 +0000"))
    lane(page, "papertrail")
    expect(page.locator("#listTitle")).to_have_text("Paper Trail")
    month = lambda name: page.locator(".pt-month", has_text=name)
    expect(month("October 2026").locator(".pt-mtot")).to_contain_text("$10.00")     # the refund comes off
    expect(month("September 2026").locator(".pt-mtot")).to_contain_text("€30.00")
    refund = page.locator(".pt-row", has_text="Refund of $2.50")
    expect(refund.locator(".pt-amount")).to_have_text("−$2.50")
    expect(refund.locator(".pt-desc")).to_contain_text("↩")
    clean(page)


# More of a lane than the page holds at once: its view sends the rows near the screen, a page of 50 on each side.
LONG = 160


def scroll_to_end(page):
    page.locator("#list").evaluate("el => el.scrollTop = el.scrollHeight - el.clientHeight")


def test_the_feed_scrolls_to_its_last_newsletter_past_what_the_page_holds_at_once(page, world):
    for i in range(LONG):        # Issue 0 the newest, Issue 159 the oldest, all older than the Loom's
        world.server.deliver(w.ADA, "INBOX", w.variant(NEWS, Message_ID=f"<issue-{i}@loom.example.test>", Subject=f"Issue {i}",
                                                       Date=f"Tue, 01 Sep 2026 {(LONG - 1 - i) // 60:02d}:{(LONG - 1 - i) % 60:02d}:00 +0000"))
    world.sync(w.ADA, "INBOX")
    lane(page, "feed")
    expect(page.locator("#count")).to_have_text(f"{LONG + 1} newsletters")
    cards = page.locator(".feed-river .fr-card")
    expect(cards.first).to_be_visible()
    assert cards.count() < LONG
    scroll_to_end(page)
    expect(page.locator(".fr-card", has_text="Issue 159")).to_be_in_viewport()
    expect(page.locator(".fr-card", has_text="five new patterns")).to_have_count(0)    # the top, let go
    assert cards.count() < LONG
    clean(page)


def test_the_paper_trail_scrolls_to_its_oldest_month_and_totals_it_whole(page, world):
    for i in range(LONG):        # 40 a month, from June to September, a dollar each: order 158 the oldest
        month = ("Sep", "Aug", "Jul", "Jun")[i // 40]
        world.server.deliver(w.ADA, "INBOX", w.variant(RECEIPT, Message_ID=f"<order-{i}@thimble.example.test>",
                                                       Subject=f"Your receipt: $1.00 paid, order {i}",
                                                       Date=f"Tue, {28 - i % 40 // 2:02d} {month} 2026 {i % 2 + 10}:00:00 +0000"))
    world.sync(w.ADA, "INBOX")
    lane(page, "papertrail")
    rows = page.locator(".paper-trail .pt-row")
    expect(rows.first).to_be_visible()
    assert rows.count() < LONG
    scroll_to_end(page)
    june = page.locator(".pt-month", has_text="June 2026")
    expect(june).to_be_attached()
    expect(june.locator(".pt-mtot")).to_contain_text("40 items")
    expect(june.locator(".pt-mtot")).to_contain_text("$40.00")
    expect(page.locator(".pt-row", has_text="order 158")).to_be_in_viewport()
    expect(page.locator(".pt-row", has_text="Your receipt for order 1042")).to_have_count(0)    # the top, let go
    assert rows.count() < LONG
    clean(page)


def test_a_receipt_with_no_amount_says_so_and_opens(page, world):
    lane(page, "papertrail")
    row = page.locator(".pt-row", has_text="Your receipt for order 1042")
    expect(row.locator(".pt-amount")).to_have_text("—")
    row.click()
    expect(page.locator(".rd-subj")).to_have_text("Your receipt for order 1042")
    expect(page.locator(".pt-row.reading")).to_have_count(1)
    page.keyboard.press("Escape")
    expect(page.locator(".pt-row.reading")).to_have_count(0)
    clean(page)


def test_j_moves_through_a_lane(page, world):
    lane(page, "papertrail")
    rows = page.locator(".pt-row")
    expect(rows.first).to_be_visible()
    subjects = rows.locator(".pt-desc").all_text_contents()
    assert len(subjects) > 1
    page.locator("#rows").hover()
    page.keyboard.press("j")
    expect(page.locator(".pt-row.reading .pt-desc")).to_have_text(subjects[0])
    page.keyboard.press("j")
    expect(page.locator(".pt-row.reading .pt-desc")).to_have_text(subjects[1])
    clean(page)


@pytest.mark.parametrize("view, name, line", [("feed", NEWS, ".fr-card"), ("papertrail", RECEIPT, ".pt-row")])
def test_k_brings_what_it_opens_in_a_lane_out_from_under_the_lists_head(page, world, view, name, line):
    for i in range(20):
        world.server.deliver(w.ADA, "INBOX", w.variant(name, Message_ID=f"<more-{i}@example.test>", Subject=f"Number {i}",
                                                       Date=f"Tue, 01 Sep 2026 10:{i:02d}:00 +0000"))
    world.sync(w.ADA, "INBOX")
    lane(page, view)
    page.locator(line, has_text="Number 5").click()
    for _ in range(10):
        page.keyboard.press("k")
        page.wait_for_timeout(100)
    expect(page.locator(f"{line}.reading")).to_contain_text("Number 15")
    opened, head = page.locator(f"{line}.reading").bounding_box(), page.locator(".listhead").bounding_box()
    assert opened["y"] >= head["y"] + head["height"] - 1
    clean(page)


def test_a_word_too_long_for_the_feed_wraps_and_the_list_scrolls_no_way_but_down(page, world):
    world.deliver(w.ADA, "INBOX", w.variant(NEWS, Message_ID="<issue-220@loom.example.test>",
                                            Subject="Donaudampfschifffahrtsgesellschaftskapitaenswitwenpension"))
    lane(page, "feed")
    expect(page.locator(".fr-card", has_text="Donaudampfschiff")).to_be_visible()
    assert page.locator("#list").evaluate("el => el.scrollWidth - el.clientWidth") == 0
    clean(page)


def test_a_lane_in_the_palette_opens_as_a_lane(page, world):
    page.goto(f"/m/{w.ADA}/INBOX")
    expect(page.locator("#monos")).not_to_be_empty()
    page.keyboard.press("ControlOrMeta+k")
    page.get_by_role("combobox", name="Command").fill("Feed (lane)")
    page.keyboard.press("Enter")
    expect(page.locator(".feed-river")).to_be_visible()
    clean(page)


@pytest.mark.parametrize("view,mark", [("feed", ".fr-card"), ("papertrail", ".pt-row")])
def test_a_lane_passes_axe(page, world, view, mark, every_theme):
    lane(page, view)
    expect(page.locator(mark).first).to_be_visible()
    page.pw.evaluate(FADES_DONE)
    found = Axe().run(page.pw, options={"iframes": False}).response["violations"]
    assert found == [], [(v["id"], [n["html"][:90] for n in v["nodes"]]) for v in found]
    clean(page)

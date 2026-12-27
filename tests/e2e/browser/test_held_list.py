"""A long list held as the core's view (#90): the page holds only the rows near the screen and says which it shows as it
scrolls, so its view sends the rows it lacks; j and k, marks, the Inbox's tabs and the reader's place read the view."""
import re

import pytest
from playwright.sync_api import expect

from fixtures import world as w

pytestmark = pytest.mark.browser

MANY = 400
# The most rows the page may hold of a list that long: what a tall screen shows and a page of 50 on each side, many times
# under the list's length.
HELD_AT_MOST = 250
# The conversations the corpus's Inbox holds before them.
CORPUS = 11


def clean(page):
    assert page.problems == [], page.problems
    assert page.blocked == [], page.blocked


def until(page, check, what):
    """Wait for something the page doesn't show, with the page free to run meanwhile."""
    for _ in range(100):
        if check():
            return
        page.pw.wait_for_timeout(50)
    raise AssertionError(what)


def a_long_inbox(world, n=MANY):
    """`n` more unread messages in Ada's Inbox, each a conversation of its own, the newest "Note 0", synced as one."""
    for i in range(n):
        world.server.deliver(w.ADA, "INBOX", w.variant(
            "ada-inbox-02-lunch-confirm.eml", Message_ID=f"<note-{i}@example.test>", Subject=f"Note {i}",
            In_Reply_To=f"<note-none-{i}@example.test>", References=f"<note-none-{i}@example.test>",
            Date=f"Sun, 01 Nov 2026 {(i // 60) % 24:02d}:{i % 60:02d}:00 +0000"))
    world.sync(w.ADA, "INBOX")


def a_long_archive(world, n=MANY):
    """`n` messages in Ada's Archive, each a conversation of its own, the newest "Note 0", synced as one."""
    for i in range(n):
        world.server.deliver(w.ADA, "Archive", w.variant(
            "ada-inbox-02-lunch-confirm.eml", Message_ID=f"<old-{i}@example.test>", Subject=f"Note {i}",
            In_Reply_To=f"<old-none-{i}@example.test>", References=f"<old-none-{i}@example.test>",
            Date=f"Sun, 01 Nov 2026 {(i // 60) % 24:02d}:{i % 60:02d}:00 +0000"))
    world.sync(w.ADA, "Archive")


def folder(page, name, title):
    page.locator(f'#folderrail .frow[data-folder="{name}"]').first.click()
    expect(page.locator("#listTitle")).to_have_text(title)


def everything(page):
    page.goto("/")
    page.get_by_role("tab", name=re.compile("^Everything")).click()
    expect(page.get_by_role("option").first).to_be_visible()


def held(page):
    return page.locator("#rows .row[data-key]")


def scroll_to(page, where):
    """The list scrolled to `where`, a share of its whole height (0 its top, 1 its end)."""
    page.locator("#list").evaluate("(el, at) => el.scrollTop = (el.scrollHeight - el.clientHeight) * at", where)


def first_on_screen(page):
    """The place of the first row the list shows whole, once the window its scroll asked for is in."""
    return int(page.pw.wait_for_function("""() => {
        const list = document.querySelector('#list'), box = list.getBoundingClientRect();
        const row = [...list.querySelectorAll('#rows .row[data-at]')].find((r) => {
            const at = r.getBoundingClientRect();
            return at.top >= box.top && at.bottom <= box.bottom;
        });
        return row && row.dataset.at;
    }""").json_value())


def subject_shown(page, subject):
    expect(page.locator("#rows .row .sj").filter(has_text=re.compile(f"^{re.escape(subject)}$"))).to_be_in_viewport()


def test_a_long_list_holds_only_the_rows_near_the_screen_wherever_it_is_scrolled(page, world):
    a_long_inbox(world)
    everything(page)
    total = MANY + CORPUS
    expect(page.locator("#count")).to_have_text(re.compile(rf"^{total} conversations"))
    assert held(page).count() < HELD_AT_MOST
    scroll_to(page, 1)
    subject_shown(page, "Re: Lunch on Thursday?")            # the oldest conversation, at the list's end
    assert held(page).count() < HELD_AT_MOST
    expect(page.locator("#rows .row .sj").filter(has_text=re.compile("^Note 399$"))).to_have_count(0)   # the top, let go
    scroll_to(page, 0.5)
    expect(held(page).filter(has=page.locator(".sj", has_text=re.compile(r"^Note \d+$"))).first).to_be_visible()
    assert held(page).count() < HELD_AT_MOST
    scroll_to(page, 0)
    subject_shown(page, "Note 399")
    clean(page)


def test_j_walks_on_past_the_rows_the_page_held_as_it_opened_and_the_reader_says_where_it_is(page, world):
    a_long_inbox(world)
    everything(page)
    scroll_to(page, 0.6)
    at = first_on_screen(page) + 2
    first = page.locator(f'#rows .row[data-at="{at}"]')
    expect(first.locator(".sj")).to_have_text(re.compile(r"^Note \d+$"))
    first.click()
    expect(page.locator(".rd-pos")).to_have_text(f"{at + 1} of {MANY + CORPUS}")
    for step in range(1, 4):
        page.keyboard.press("j")
        expect(page.locator(f'#rows .row[data-at="{at + step}"]')).to_have_attribute("aria-selected", "true")
    expect(page.locator(".rd-pos")).to_have_text(f"{at + 4} of {MANY + CORPUS}")
    clean(page)


def test_marks_scrolled_far_out_of_what_the_page_holds_are_still_filed_together(page, world):
    a_long_inbox(world)
    everything(page)
    top = held(page).filter(has=page.locator(".sj", has_text=re.compile("^Note 399$")))
    top.hover()
    top.locator(".cbx").click()
    scroll_to(page, 1)
    end = held(page).filter(has=page.locator(".sj", has_text=re.compile(r"^Note 0$")))
    expect(end).to_be_visible()
    end.hover()
    end.locator(".cbx").click()
    expect(page.locator(".bulkbar .bcount")).to_have_text("2 selected")
    expect(page.locator(".rows-box .row", has_text="Note 399")).to_have_count(0)   # the page no longer holds it
    page.locator(".bulkbar .bb").filter(has_text="Archive").click()
    expect(page.locator("#toast")).to_have_text("Archived 2")
    clean(page)


def test_a_marked_conversation_that_mail_takes_up_out_of_the_rows_held_is_filed_still(page, app, world):
    def cloth(n, date):
        world.server.deliver(w.ADA, "INBOX", w.variant(
            "ada-inbox-02-lunch-confirm.eml", Message_ID=f"<cloth-{n}@example.test>", Subject="Cloth", Date=date,
            In_Reply_To="<cloth-0@example.test>", References="<cloth-0@example.test>"))

    a_long_inbox(world)
    cloth(1, "Sun, 01 Nov 2026 03:20:30 +0000")                    # two of it, in the middle of the list
    cloth(2, "Sun, 01 Nov 2026 03:20:31 +0000")
    world.sync(w.ADA, "INBOX")
    everything(page)
    scroll_to(page, 0.5)
    row = held(page).filter(has_text="Cloth")
    expect(row.locator(".thr-count")).to_have_text("2")
    row.hover()
    row.locator(".cbx").click()
    cloth(3, "Mon, 02 Nov 2026 04:59:00 +0000")
    assert app.post("/api/refresh", {}).json["ok"]
    app.settle()
    expect(row).to_have_count(0)                                   # gone up to the list's top, which the page doesn't hold
    expect(page.locator(".bulkbar .bcount")).to_have_text("1 selected")
    page.keyboard.press("e")
    expect(page.locator("#toast")).to_have_text("Archived 1")
    scroll_to(page, 0)
    subject_shown(page, "Note 399")
    expect(row).to_have_count(0)
    clean(page)


def test_each_inbox_tab_counts_the_whole_list_and_holds_only_its_own_rows(page, world):
    a_long_inbox(world)
    page.goto("/")
    unread = page.get_by_role("tab", name=re.compile("^Unread"))
    unread.click()
    expect(unread).to_have_attribute("aria-selected", "true")
    expect(unread.locator(".n")).to_have_text(str(MANY + CORPUS - 1))     # the corpus's CI note is read
    expect(page.get_by_role("tab", name=re.compile("^Everything")).locator(".n")).to_have_text(str(MANY + CORPUS))
    expect(page.get_by_role("option").first).to_be_visible()
    assert held(page).count() < HELD_AT_MOST
    scroll_to(page, 1)
    expect(held(page).last).to_be_in_viewport()
    assert held(page).filter(has=page.locator(".sj", has_text="Build #412")).count() == 0   # read: not in this tab
    clean(page)


def lands(app, world, n, tag="late"):
    """`n` messages that land in Ada's Inbox while the page is open, each a conversation of its own and newer than any
    there, "Late 0" the newest: a round of the sync stores them, and the event stream says new mail came."""
    for i in range(n):
        world.server.deliver(w.ADA, "INBOX", w.variant(
            "ada-inbox-02-lunch-confirm.eml", Message_ID=f"<{tag}-{i}@example.test>", Subject=f"Late {i}",
            In_Reply_To=f"<{tag}-none-{i}@example.test>", References=f"<{tag}-none-{i}@example.test>",
            Date=f"Mon, 02 Nov 2026 04:{59 - i:02d}:00 +0000"))
    assert app.post("/api/refresh", {}).json["ok"]
    app.settle()


def test_mail_that_lands_moves_the_rows_held_without_opening_the_list_again_and_the_row_on_screen_stays(page, app, world):
    a_long_inbox(world)
    everything(page)
    scroll_to(page, 0.5)
    on_screen = page.locator(f'#rows .row[data-at="{first_on_screen(page) + 2}"]')
    subject = on_screen.locator(".sj").text_content()
    at, top = int(on_screen.get_attribute("data-at")), on_screen.bounding_box()["y"]
    opened, heard = page.views("open"), page.views("hear")
    lands(app, world, 3)
    expect(page.locator("#count")).to_have_text(re.compile(rf"^{MANY + CORPUS + 3} conversations"))
    again = held(page).filter(has=page.locator(".sj", has_text=re.compile(f"^{re.escape(subject)}$")))
    expect(again).to_have_attribute("data-at", str(at + 3))            # three rows came above it
    assert abs(again.bounding_box()["y"] - top) < 2                    # and it stayed where it stood on screen
    assert heard and opened == []                                      # the view sent what moved: nothing opened again
    assert held(page).count() < HELD_AT_MOST
    scroll_to(page, 0)
    subject_shown(page, "Late 0")
    clean(page)


def test_the_reader_and_the_marks_keep_their_place_as_mail_lands_above_them(page, app, world):
    a_long_inbox(world)
    everything(page)
    total = MANY + CORPUS
    page.locator('#rows .row[data-at="5"]').click()
    expect(page.locator(".rd-pos")).to_have_text(f"6 of {total}")
    open_subject = page.locator(".rd-subj").text_content()
    marked = page.locator('#rows .row[data-at="8"]')
    marked_subject = marked.locator(".sj").text_content()
    marked.hover()
    marked.locator(".cbx").click()
    expect(page.locator(".bulkbar .bcount")).to_have_text("1 selected")
    lands(app, world, 2)
    expect(page.locator(".rd-pos")).to_have_text(f"8 of {total + 2}")
    expect(page.locator(".rd-subj")).to_have_text(open_subject)
    expect(page.locator('#rows .row[data-at="7"]')).to_have_attribute("aria-selected", "true")
    expect(page.locator('#rows .row[data-at="10"] .sj')).to_have_text(marked_subject)
    expect(page.locator('#rows .row[data-at="10"]')).to_have_attribute("aria-checked", "true")
    expect(page.locator(".bulkbar .bcount")).to_have_text("1 selected")
    page.keyboard.press("j")
    expect(page.locator(".rd-pos")).to_have_text(f"9 of {total + 2}")
    clean(page)


def test_a_message_read_in_the_unread_tab_stays_where_it_stands_as_the_list_hears_a_change(page, app, world):
    page.goto("/")
    unread = page.get_by_role("tab", name=re.compile("^Unread"))
    unread.click()                                                     # opened with nothing in the reader
    expect(unread).to_have_attribute("aria-selected", "true")
    row = page.locator('#rows .row[data-at="1"]')
    subject = row.locator(".sj").text_content()
    with page.expect_command("opened") as seen:   # read once the reader dwells on it
        row.click()
    assert seen.value.status == 200, seen.value.text()
    total = int(re.match(r"\d+ of (\d+)$", page.locator(".rd-pos").text_content()).group(1))
    lands(app, world, 1)
    expect(page.locator(".rd-pos")).to_have_text(f"3 of {total + 1}")
    again = held(page).filter(has=page.locator(".sj", has_text=re.compile(f"^{re.escape(subject)}$")))
    expect(again).to_have_attribute("data-at", "2")                    # the one landed came above it, and it stayed
    expect(again).to_have_attribute("aria-selected", "true")
    page.keyboard.press("j")
    expect(page.locator(".rd-pos")).to_have_text(f"4 of {total + 1}")
    clean(page)


@pytest.mark.parametrize("how", ["phone", "focus reading"])
def test_a_hidden_list_asks_for_no_rows_and_keeps_the_one_open_in_the_reader(page, world, how):
    a_long_inbox(world)
    if how == "phone":
        page.set_viewport_size({"width": 400, "height": 800})
    everything(page)
    page.wait_for_timeout(300)
    asked = page.views("show")
    page.locator('#rows .row[data-at="5"]').click()
    total = MANY + CORPUS
    expect(page.locator(".rd-pos")).to_have_text(f"6 of {total}")
    if how == "focus reading":
        page.keyboard.press("Enter")
        expect(page.locator("body")).to_have_class(re.compile("read-focus"))
    expect(page.locator("#list")).to_be_hidden()
    page.wait_for_timeout(1000)
    assert asked == []                   # hidden, the list shows nothing, so it asks for no rows
    expect(page.locator('#rows .row[data-at="5"]')).to_have_count(1)
    if how == "phone":
        page.get_by_role("button", name="Next message").click()
    else:
        page.keyboard.press("j")
    expect(page.locator(".rd-pos")).to_have_text(f"7 of {total}")
    clean(page)


@pytest.mark.parametrize("landed", [0, 5])
@pytest.mark.parametrize("how", ["phone", "focus reading", "narrow window"])
def test_a_list_stands_where_it_was_scrolled_once_it_shows_again(page, app, world, how, landed):
    a_long_inbox(world)
    if how != "focus reading":
        page.set_viewport_size({"width": 400 if how == "phone" else 1024, "height": 800})
    everything(page)
    scroll_to(page, 0.4)
    row = page.locator(f'#rows .row[data-at="{first_on_screen(page) + 1}"]')
    subject, stood = row.locator(".sj").text_content(), row.bounding_box()["y"]
    row.click()
    if how == "focus reading":
        page.keyboard.press("Enter")
    elif how == "narrow window":
        page.set_viewport_size({"width": 800, "height": 800})
    expect(page.locator("#list")).to_be_hidden()
    page.wait_for_timeout(300)                              # drawn again, hidden, as the message is read
    if landed:
        lands(app, world, landed)
        expect(page.locator(".rd-pos")).to_have_text(re.compile(rf" of {MANY + CORPUS + landed}$"))
    if how == "focus reading":
        page.keyboard.press("Escape")
    elif how == "narrow window":
        page.set_viewport_size({"width": 1024, "height": 800})
    else:
        page.go_back()
    expect(page.locator("#list")).to_be_visible()
    page.wait_for_timeout(300)
    again = held(page).filter(has=page.locator(".sj", has_text=re.compile(f"^{re.escape(subject)}$")))
    assert abs(again.bounding_box()["y"] - stood) < 2
    clean(page)


# A row well inside the list's screen, and where one stands now.
WELL_IN = """() => {
    const top = document.querySelector('#list').getBoundingClientRect().top + 250;
    const row = [...document.querySelectorAll('#rows .row[data-at]')].find((r) => r.getBoundingClientRect().top > top);
    return [row.dataset.key, row.getBoundingClientRect().top];
}"""
TOP_OF = "(key) => document.querySelector(`#rows .row[data-key='${key}']`)?.getBoundingClientRect().top"


def test_the_row_on_screen_stays_in_sight_as_the_list_is_made_wider(page, world):
    a_long_inbox(world)

    def with_gists(route):
        answer = route.fetch(headers={**route.request.headers, "sec-fetch-site": "same-origin"})     # as the page's own
        said = answer.json()
        for sent in (said.get("batch") or {}).get("ranges", []):
            for row in sent["rows"]:
                row["summary"] = " ".join(["words"] * (6 + row["key"] % 17))     # one line or two, by the list's width
        route.fulfill(response=answer, json=said)

    for asked in ("open", "show", "hear"):
        page.pw.route(f"**/api/view/{asked}", with_gists)
    everything(page)
    scroll_to(page, 0.5)
    page.wait_for_timeout(500)
    key, stood = page.evaluate(WELL_IN)
    bar = page.get_by_role("separator").bounding_box()
    page.mouse.move(bar["x"] + bar["width"] / 2, bar["y"] + 300)
    page.mouse.down()
    for by in range(20, 201, 20):
        page.mouse.move(bar["x"] + bar["width"] / 2 + by, bar["y"] + 300)
        page.wait_for_timeout(40)
    page.mouse.up()
    page.wait_for_timeout(300)
    # The first row on screen is the one held, and those between the two take fewer lines.
    assert stood - 120 < page.evaluate(TOP_OF, key) <= stood + 2
    clean(page)


def test_the_word_of_new_mail_moves_no_row_of_a_list_scrolled_nor_does_what_it_says_a_moment_later(page, app, world, ai):
    a_long_archive(world)
    page.goto("/")
    folder(page, "Archive", "Archive")
    expect(held(page).first).to_be_visible()
    scroll_to(page, 0.4)
    page.wait_for_timeout(500)
    key, stood = page.evaluate(WELL_IN)
    page.evaluate("""(key) => {
        const top = () => document.querySelector(`#rows .row[data-key='${key}']`).getBoundingClientRect().top;
        window.stoodAt = [top()];
        const look = () => { window.stoodAt.push(top()); requestAnimationFrame(look); };
        requestAnimationFrame(look);
    }""", key)
    asked = []
    page.pw.route("**/api/briefing/since?*", lambda route: asked.append(route))
    lands(app, world, 1)
    pill = page.locator("#newPill")
    expect(pill).to_be_attached()
    page.wait_for_timeout(300)
    assert max(abs(at - stood) for at in page.evaluate("window.stoodAt")) < 2
    tall = pill.bounding_box()["height"]
    until(page, lambda: asked, "the pill's line was never asked for")
    asked[0].fulfill(json={"ok": True, "empty": False, "headline": "Lin asks whether Thursday still suits you.", "items": []})
    expect(pill.locator(".np-delta")).to_be_attached()
    page.wait_for_timeout(300)
    assert pill.bounding_box()["height"] > tall + 10
    assert abs(page.evaluate(TOP_OF, key) - stood) < 2
    clean(page)


def test_a_list_at_its_very_top_shows_mail_as_it_lands(page, app, world):
    a_long_inbox(world, 40)
    everything(page)
    expect(held(page).first).to_be_visible()
    page.wait_for_timeout(300)
    lands(app, world, 2)
    subject_shown(page, "Late 0")
    page.wait_for_timeout(300)
    assert page.locator("#list").evaluate("el => el.scrollTop") == 0
    # The marked rows' bar comes over the rows, and the row marked stays under the pointer.
    row = page.locator('#rows .row[data-at="3"]')
    stood = row.bounding_box()["y"]
    row.hover()
    row.locator(".cbx").click()
    expect(page.locator(".bulkbar")).to_be_visible()
    page.wait_for_timeout(100)
    assert abs(row.bounding_box()["y"] - stood) < 2
    clean(page)


@pytest.mark.parametrize("marked", [1, 3])
def test_a_list_at_its_top_stays_there_as_its_first_rows_are_marked_and_filed(page, app, world, marked):
    a_long_inbox(world, 40)
    everything(page)
    for at in range(marked):
        row = page.locator(f'#rows .row[data-at="{at}"]')
        row.hover()
        row.locator(".cbx").click()
    expect(page.locator(".bulkbar .bcount")).to_have_text(f"{marked} selected")
    page.locator(".bulkbar .bb").filter(has_text="Archive").click()
    expect(page.locator("#toast")).to_have_text(f"Archived {marked}")
    expect(page.locator("#count")).to_have_text(re.compile(rf"^{40 + CORPUS - marked} conversations"))
    page.wait_for_timeout(300)
    assert page.locator("#list").evaluate("el => el.scrollTop") == 0
    lands(app, world, 1)
    subject_shown(page, "Late 0")
    clean(page)


def test_a_first_row_that_leaves_its_tab_leaves_no_gap(page, world):
    page.goto("/")
    page.get_by_role("tab", name=re.compile("^Unread")).click()
    first = page.locator('#rows .row[data-at="0"]')
    stood = first.bounding_box()["y"]
    with page.expect_command("opened"):            # read once the reader dwells on it
        first.click()
    page.keyboard.press("Escape")
    expect(first).to_have_count(0)
    page.wait_for_timeout(300)
    assert abs(held(page).first.bounding_box()["y"] - stood) < 2
    clean(page)


def test_a_list_come_to_from_one_that_was_scrolled_starts_at_its_top(page, world):
    a_long_inbox(world)
    a_long_archive(world)
    everything(page)
    folder(page, "Archive", "Archive")
    expect(page.locator(".rd-pos")).to_have_text(re.compile(r"^1 of "))
    scroll_to(page, 0.4)
    expect(held(page).first).not_to_have_attribute("data-at", "0")
    folder(page, "INBOX", "Inbox")
    expect(held(page).first).to_have_attribute("data-at", "0")
    expect(held(page).first).to_be_in_viewport()
    assert page.locator("#list").evaluate("el => el.scrollTop") == 0
    clean(page)


def test_k_brings_the_row_it_opens_out_from_under_the_lists_head(page, world):
    a_long_inbox(world, 40)
    everything(page)
    scroll_to(page, 0.5)
    page.locator(f'#rows .row[data-at="{first_on_screen(page) + 3}"]').click()
    for _ in range(6):
        page.keyboard.press("k")
        page.wait_for_timeout(100)
    row, head = page.locator('#rows .row[aria-selected="true"]').bounding_box(), page.locator(".listhead").bounding_box()
    assert row["y"] >= head["y"] + head["height"] - 1
    clean(page)


def test_marks_stay_as_other_messages_open_and_as_a_row_is_filed_or_snoozed_on_its_own(page, world):
    a_long_inbox(world, 12)
    everything(page)
    count = page.locator(".bulkbar .bcount")
    page.locator('#rows .row[data-at="0"]').click()
    for n in (1, 2, 3):
        page.keyboard.press("x")
        expect(count).to_have_text(f"{n} selected")
        page.keyboard.press("j")
    expect(count).to_have_text("3 selected")
    away = held(page).nth(6)
    subject = away.locator(".sj").text_content()
    away.hover()
    away.locator('[data-racts="snooze"]').click()
    page.get_by_role("dialog", name="Snooze until").locator('button[data-preset="tomorrow"]').click()
    expect(held(page).filter(has=page.locator(".sj", has_text=re.compile(f"^{re.escape(subject)}$")))).to_have_count(0)
    expect(count).to_have_text("3 selected")
    folder(page, "Archive", "Archive")
    expect(page.locator(".bulkbar")).to_be_hidden()          # marks are of the list they were made in
    clean(page)


def test_the_word_of_new_mail_elsewhere_stays_in_sight_over_a_list_at_its_top(page, app, world):
    a_long_archive(world, 40)
    page.goto("/")
    folder(page, "Archive", "Archive")
    expect(held(page).first).to_be_visible()
    lands(app, world, 1)
    pill = page.locator("#newPill")
    expect(pill).to_be_in_viewport()
    page.wait_for_timeout(1500)                             # the digest read again draws the page once more
    assert page.locator("#list").evaluate("el => el.scrollTop") == 0
    pill.click()                                            # nothing stands over it
    expect(page.locator("#listTitle")).to_have_text("Inbox")
    clean(page)


def test_a_marked_row_filed_on_its_own_is_no_longer_marked_and_the_marked_verbs_never_reach_it(page, world):
    everything(page)
    first, second = held(page).nth(0), held(page).nth(1)
    filed = first.locator(".sj").text_content()
    first.hover()
    first.locator(".cbx").click()
    expect(page.locator(".bulkbar .bcount")).to_have_text("1 selected")
    first.locator('.ract[title^="Archive"]').click()
    expect(page.locator("#toast")).to_have_text(re.compile("^Archived"))
    expect(held(page).filter(has=page.locator(".sj", has_text=re.compile(f"^{re.escape(filed)}$")))).to_have_count(0)
    expect(page.locator(".bulkbar")).to_be_hidden()
    second = held(page).nth(0)
    second.hover()
    second.locator(".cbx").click()
    expect(page.locator(".bulkbar .bcount")).to_have_text("1 selected")
    page.locator(".bulkbar .bb").filter(has_text="Archive").click()
    expect(page.locator("#toast")).to_have_text("Archived 1")
    clean(page)


def test_a_folder_come_back_to_after_scrolling_it_opens_at_its_top_on_its_first_message(page, world):
    a_long_archive(world)
    page.goto("/")
    folder(page, "Archive", "Archive")
    expect(page.locator(".rd-pos")).to_have_text(re.compile(r"^1 of "))
    first = page.locator(".rd-subj").text_content()
    scroll_to(page, 0.7)
    expect(held(page).first).not_to_have_attribute("data-at", "0")      # the page let go of the folder's top
    folder(page, "INBOX", "Inbox")
    folder(page, "Archive", "Archive")
    expect(page.locator(".rd-pos")).to_have_text(re.compile(r"^1 of "))
    expect(page.locator(".rd-subj")).to_have_text(first)
    expect(held(page).first).to_have_attribute("data-at", "0")
    expect(held(page).first).to_be_in_viewport()
    clean(page)


def test_the_reader_keeps_its_place_as_the_list_scrolls_away_from_it_and_j_k_and_next_go_on_from_there(page, world):
    a_long_archive(world)
    page.goto("/")
    folder(page, "Archive", "Archive")
    total = MANY + 1                        # the corpus's Archive holds one conversation
    position = page.locator(".rd-pos")
    expect(position).to_have_text(f"1 of {total}")
    away = page.locator('#rows .row[data-at="0"]')
    scroll_to(page, 1)
    expect(away).to_have_count(0)           # the page let go of the row open in the reader
    expect(position).to_have_text(f"1 of {total}")
    page.keyboard.press("j")
    expect(position).to_have_text(f"2 of {total}")
    expect(page.locator('#rows .row[data-at="1"]')).to_have_attribute("aria-selected", "true")
    scroll_to(page, 1)
    expect(page.locator('#rows .row[data-at="1"]')).to_have_count(0)
    page.get_by_role("button", name="Next message").click()
    expect(position).to_have_text(f"3 of {total}")
    scroll_to(page, 1)
    expect(page.locator('#rows .row[data-at="2"]')).to_have_count(0)
    page.keyboard.press("k")
    expect(position).to_have_text(f"2 of {total}")
    scroll_to(page, 1)
    expect(page.locator('#rows .row[data-at="1"]')).to_have_count(0)
    page.keyboard.press("x")                # marks the copy open, though the page doesn't hold its row
    expect(page.locator(".bulkbar .bcount")).to_have_text("1 selected")
    page.locator(".bulkbar .bb").filter(has_text="Delete").click()
    expect(page.locator("#toast")).to_have_text("Trashed 1")
    clean(page)


SHOW, HEAR = "**/api/view/show", "**/api/view/hear"


@pytest.mark.parametrize("key, said", [("w", "^Muted$"), ("e", "^Archived")], ids=["muted", "archived"])
def test_a_list_told_twice_at_once_that_it_changed_hears_it_from_the_view_it_shows_and_keeps_that_view_open(page, world, key, said):
    everything(page)
    r = held(page).filter(has=page.locator(".thr-count")).filter(has_text="unch").first
    r.click()
    expect(page.locator("#thread .tmsg")).to_have_count(3)
    opened, closed = page.views("open"), page.views("close")
    first = []
    page.pw.route(HEAR, lambda route: first.append(route) if not first else route.continue_())
    with page.pw.expect_request(HEAR):                    # told as the server answers, and as its event says
        page.keyboard.press(key)
    expect(page.locator("#toast")).to_have_text(re.compile(said))
    with page.pw.expect_response(HEAR):                   # the first told answers late, and the other waits for it
        first[0].continue_()
    with page.pw.expect_response(SHOW) as shown:
        page.set_viewport_size({"width": 1440, "height": 500})     # the list shows fewer rows, and says so to its view
    assert shown.value.status == 200, shown.value.text()
    expect(r).to_have_count(0)
    assert opened == [] and closed == [], "the list was opened again, or its view let go"
    clean(page)


def test_a_message_read_from_a_search_for_unread_mail_stays_in_it_until_the_reader_moves_on(page, app, world):
    a_long_inbox(world, 5)
    page.goto("/search?q=is%3Aunread")
    notes = held(page).filter(has=page.locator(".sj", has_text=re.compile(r"^Note \d$")))
    expect(notes).to_have_count(5)
    name = notes.nth(1).locator(".sj").text_content()
    with page.expect_command("opened"):   # read once the reader dwells on it
        notes.nth(1).click()
    lands(app, world, 1)                                  # and the search hears of a change
    late = held(page).filter(has=page.locator(".sj", has_text=re.compile("^Late 0$")))
    expect(late).to_have_count(1)
    expect(notes).to_have_count(5)
    expect(notes.nth(1).locator(".sj")).to_have_text(name)
    expect(notes.nth(1)).to_have_attribute("aria-selected", "true")
    with page.expect_command("opened"):
        page.keyboard.press("j")
    lands(app, world, 1, tag="later")
    expect(late).to_have_count(2)
    expect(notes).to_have_count(4)                        # the reader moved on: it is no longer unread
    expect(notes.filter(has_text=name)).to_have_count(0)
    clean(page)


def test_marking_a_row_moves_nothing_and_its_bar_is_one_line_inside_the_list(page, world):
    page.goto("/")
    page.get_by_role("tab", name=re.compile("^Everything")).click()
    row = page.get_by_role("option").first
    expect(row).to_be_visible()
    before = row.bounding_box()
    row.hover()
    row.locator(".cbx").click()
    bar, box = page.get_by_role("toolbar", name="Marked messages"), page.locator("#list").bounding_box()
    expect(bar).to_be_visible()
    assert row.bounding_box() == before
    shown = [b.bounding_box() for b in bar.get_by_role("button").all()]
    assert len({round(b["y"]) for b in shown}) == 1, shown
    assert all(b["x"] >= box["x"] and b["x"] + b["width"] <= box["x"] + box["width"] for b in shown), (box, shown)
    # A folder with no tabs has all its head under the bar.
    page.get_by_role("button", name="Clear the marks").click()
    expect(bar).to_have_count(0)
    page.locator("#folderrail .frow", has_text="Sent").click()
    expect(page.locator("#listTitle")).to_have_text("Sent")
    row.hover()
    row.locator(".cbx").click()
    head = page.locator(".listhead").bounding_box()
    assert abs(bar.bounding_box()["y"] - head["y"]) < 2
    clean(page)

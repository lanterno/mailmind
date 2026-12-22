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
            "ada-inbox-02-lunch-confirm.eml", Message_ID=f"<note-{i}@example.test>", Subject=f"Note {i}",
            In_Reply_To=f"<note-none-{i}@example.test>", References=f"<note-none-{i}@example.test>",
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


def asks(page, path):
    """The bodies of each request the page sends to `path` from now on."""
    asked = []
    page.pw.on("request", lambda req: asked.append(req.post_data) if req.url.endswith(path) else None)
    return asked


def test_mail_that_lands_moves_the_rows_held_without_opening_the_list_again_and_the_row_on_screen_stays(page, app, world):
    a_long_inbox(world)
    everything(page)
    scroll_to(page, 0.5)
    on_screen = page.locator(f'#rows .row[data-at="{first_on_screen(page) + 2}"]')
    subject = on_screen.locator(".sj").text_content()
    at, top = int(on_screen.get_attribute("data-at")), on_screen.bounding_box()["y"]
    opened, heard = asks(page, "/api/view/open"), asks(page, "/api/view/changed")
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
    with page.pw.expect_response(re.compile(r"/api/command/flag$")) as seen:   # read once the reader dwells on it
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


def asks_for_rows(page):
    """Each window the page asks a held list's view for, from now on."""
    asked = []
    page.pw.on("request", lambda req: asked.append(req.post_data) if req.url.endswith("/api/view/visible") else None)
    return asked


@pytest.mark.parametrize("how", ["phone", "focus reading"])
def test_a_hidden_list_asks_for_no_rows_and_keeps_the_one_open_in_the_reader(page, world, how):
    a_long_inbox(world)
    if how == "phone":
        page.set_viewport_size({"width": 400, "height": 800})
    everything(page)
    page.wait_for_timeout(300)
    asked = asks_for_rows(page)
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


VISIBLE, CHANGED = (re.compile(rf"/api/view/{verb}$") for verb in ("visible", "changed"))


@pytest.mark.parametrize("key, said", [("w", "^Muted$"), ("e", "^Archived")], ids=["muted", "archived"])
def test_a_list_told_twice_at_once_that_it_changed_hears_it_from_the_view_it_shows_and_keeps_that_view_open(page, world, key, said):
    everything(page)
    r = held(page).filter(has=page.locator(".thr-count")).filter(has_text="unch").first
    r.click()
    expect(page.locator("#thread .tmsg")).to_have_count(3)
    opened, closed = asks(page, "/api/view/open"), asks(page, "/api/view/close")
    first = []
    page.pw.route(CHANGED, lambda route: first.append(route) if not first else route.continue_())
    with page.pw.expect_request(CHANGED):                 # told as the server answers, and as its event says
        page.keyboard.press(key)
    expect(page.locator("#toast")).to_have_text(re.compile(said))
    with page.pw.expect_response(CHANGED):                # the first told answers late, and the other waits for it
        first[0].continue_()
    with page.pw.expect_response(VISIBLE) as shown:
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
    read = re.compile(r"/api/command/flag$")
    with page.pw.expect_response(read):                   # read once the reader dwells on it
        notes.nth(1).click()
    lands(app, world, 1)                                  # and the search hears of a change
    late = held(page).filter(has=page.locator(".sj", has_text=re.compile("^Late 0$")))
    expect(late).to_have_count(1)
    expect(notes).to_have_count(5)
    expect(notes.nth(1).locator(".sj")).to_have_text(name)
    expect(notes.nth(1)).to_have_attribute("aria-selected", "true")
    with page.pw.expect_response(read):
        page.keyboard.press("j")
    lands(app, world, 1, tag="later")
    expect(late).to_have_count(2)
    expect(notes).to_have_count(4)                        # the reader moved on: it is no longer unread
    expect(notes.filter(has_text=name)).to_have_count(0)
    clean(page)

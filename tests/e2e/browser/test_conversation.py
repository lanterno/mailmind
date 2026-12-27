"""A conversation open in the reader as its mail changes (#90): what arrives in it shows under what is being read, closed
and unread until it is opened, and moves nothing; its row in the list stays chosen, though another message shows for it by
then; and what is being read stays when the server has no more of it, or has it under another conversation."""
import re

import pytest
from playwright.sync_api import expect

from fakes import anthropic_api as fa
from fixtures import world as w

pytestmark = pytest.mark.browser

CONFIRM = "ada-inbox-02-lunch-confirm.eml"
OPEN = re.compile(r"\bopen\b")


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


def lands(app, world, subject, mid, *answers, minute=0):
    """A message in Ada's Inbox that answers those of `answers`, newer than any there: a round of the sync stores it, and
    the event stream says new mail came."""
    refs = " ".join(answers) or f"<none-{mid}@example.test>"
    world.server.deliver(w.ADA, "INBOX", w.variant(
        CONFIRM, Message_ID=f"<{mid}@example.test>", Subject=subject, In_Reply_To=refs.split()[-1], References=refs,
        Date=f"Mon, 02 Nov 2026 04:{minute:02d}:00 +0000"))
    assert app.post("/api/refresh", {}).json["ok"]
    app.settle()


def everything(page):
    page.goto("/")
    page.get_by_role("tab", name=re.compile("^Everything")).click()
    expect(page.get_by_role("option").first).to_be_visible()


def mark(row):
    row.hover()
    row.locator(".cbx").click()


def turns(page):
    return page.locator("#thread .tmsg")


def lunch(page, n=3):
    """The lunch conversation, opened from its row."""
    r = page.locator("#rows .row[data-key]").filter(has=page.locator(".thr-count")).filter(has_text="unch").first
    r.click()
    expect(turns(page)).to_have_count(n)
    return r


def test_mail_that_arrives_in_the_conversation_leaves_the_reply_being_written_under_it(page, app, world):
    everything(page)
    lunch(page)
    page.keyboard.press("r")
    box = page.locator("#reader #composeModal").get_by_role("textbox", name="message body")
    expect(box).to_be_visible()
    page.keyboard.type("See you there")
    lands(app, world, "Re: Lunch on Thursday?", "moved", "<lunch-3@lin.example.test>")
    expect(turns(page)).to_have_count(4)
    expect(box).to_have_value(re.compile("^See you there"))
    page.keyboard.type("!")                                     # and the cursor with it
    expect(box).to_have_value(re.compile("^See you there!"))
    clean(page)


def test_mail_that_arrives_in_the_conversation_open_waits_under_what_is_read_and_its_row_stays_chosen(page, app, world):
    everything(page)
    lunch(page)
    frame = turns(page).nth(2).locator("iframe.rd-iframe")
    expect(frame).to_be_visible()
    frame.evaluate("(el) => { el.dataset.held = 'yes'; }")
    app.settle()
    asked = page.commands("opened")
    lands(app, world, "Re: Lunch on Thursday?", "moved", "<lunch-3@lin.example.test>")
    came = turns(page).nth(3)
    expect(came).to_be_visible()
    expect(came).not_to_have_class(OPEN)
    expect(came.locator(".tnew")).to_have_text("Unread")
    expect(turns(page).nth(2)).to_have_class(OPEN)
    expect(frame).to_have_attribute("data-held", "yes")                  # what is being read wasn't loaded again
    expect(page.locator(".rd-subj .thr-n")).to_have_text("4 messages")
    # Its row is at the list's top now, by the message that came, and is the one chosen still.
    top = page.locator("#rows .row[data-key]").first
    expect(top).to_have_attribute("aria-selected", "true")
    expect(top.locator(".thr-count")).to_have_text("4")
    expect(page.locator(".rd-pos")).to_have_text(re.compile("^1 of "))
    page.heard_all_asked()
    assert asked == [], "marked read, though nobody opened it"
    with page.expect_command("opened"):
        came.locator(".tmsg-hd").click()
    expect(came).to_have_class(OPEN)
    expect(came.locator(".tnew")).to_have_count(0)
    page.keyboard.press("j")                                             # on from its row, not from the list's top
    expect(page.locator("#rows .row[data-key]").nth(1)).to_have_attribute("aria-selected", "true")
    clean(page)


def test_a_conversation_opened_again_after_mail_came_in_it_opens_on_what_came(page, app, world):
    everything(page)
    lunch(page)
    page.keyboard.press("k")
    expect(turns(page)).to_have_count(0)
    lands(app, world, "Re: Lunch on Thursday?", "moved", "<lunch-3@lin.example.test>")
    with page.expect_command("opened"):
        lunch(page, 4)
    expect(turns(page).nth(3)).to_have_class(OPEN)
    expect(turns(page).nth(3).locator("iframe.rd-iframe")).to_be_visible()
    clean(page)


def test_archiving_a_conversation_mail_came_in_files_all_of_it_and_goes_on_to_the_next(page, app, world):
    everything(page)
    lunch(page)
    lands(app, world, "Re: Lunch on Thursday?", "moved", "<lunch-3@lin.example.test>")
    expect(turns(page)).to_have_count(4)
    expect(page.locator("#rows .row[data-key]").first).to_have_attribute("aria-selected", "true")
    after = page.locator("#rows .row[data-key]").nth(1).get_attribute("data-key")
    page.keyboard.press("e")
    expect(page.locator("#toast")).to_have_text("Archived 3 messages")
    expect(page.locator("#rows .row[data-key]").first).to_have_attribute("data-key", after)
    expect(page.locator("#rows .row[data-key]").first).to_have_attribute("aria-selected", "true")
    clean(page)


def test_the_conversation_read_in_unread_stays_there_as_mail_that_came_in_it_is_read(page, app, world):
    lands(app, world, "Re: Lunch on Thursday?", "first", "<lunch-3@lin.example.test>")
    page.goto("/")
    page.get_by_role("tab", name=re.compile("^Unread")).click()
    lunch(page, 4)
    lands(app, world, "Re: Lunch on Thursday?", "second", "<lunch-3@lin.example.test>", minute=1)
    came = turns(page).nth(4)
    with page.expect_command("opened"):
        came.locator(".tmsg-hd").click()
    lands(app, world, "Something else", "else", minute=2)
    expect(page.locator("#rows .row[data-key]").filter(has_text="Something else")).to_have_count(1)
    r = page.locator("#rows .row[data-key]").filter(has=page.locator(".thr-count")).filter(has_text="unch")
    expect(r).to_have_count(1)
    expect(r).to_have_attribute("aria-selected", "true")
    clean(page)


@pytest.mark.parametrize("read", ["Cloth", "Thread"])     # one of the two goes on under the other's id: each is read once
def test_a_conversation_joined_to_another_while_it_is_read_goes_on_with_all_of_it(page, app, world, read):
    for i, name in enumerate(("Cloth", "Thread")):
        lands(app, world, name, f"{name.lower()}-1", minute=2 * i)
        lands(app, world, f"Re: {name}", f"{name.lower()}-2", f"<{name.lower()}-1@example.test>", minute=2 * i + 1)
    everything(page)
    page.locator("#rows .row[data-key]").filter(has_text=read).first.click()
    expect(turns(page)).to_have_count(2)
    here = turns(page).nth(1)
    expect(here.locator("iframe.rd-iframe")).to_be_visible()
    key = here.get_attribute("data-key")
    app.settle()
    asked = page.commands("opened")
    lands(app, world, "Re: Cloth", "both", "<cloth-1@example.test>", "<thread-1@example.test>", minute=9)
    expect(turns(page)).to_have_count(5)
    expect(page.locator("#thread .tmsg.open")).to_have_count(1)           # what was being read, and nothing else
    expect(page.locator("#thread .tmsg.open")).to_have_attribute("data-key", key)
    expect(turns(page).nth(4).locator(".tnew")).to_have_text("Unread")
    expect(page.locator("#rows .row[data-key]").first).to_have_attribute("aria-selected", "true")
    page.heard_all_asked()
    assert asked == [], "what came was marked read, though nobody opened it"
    page.keyboard.press("e")
    expect(page.locator("#toast")).to_have_text("Archived 5 messages")
    clean(page)


def gone(world, *mids):
    """These messages of Ada's Inbox deleted on another device."""
    with world.server.lock:
        box = world.server.mailbox(w.ADA, "INBOX")
        for uid in [u for u, m in box.messages.items() if (m.headers().get("Message-ID") or "").strip() in mids]:
            del box.messages[uid]


def test_the_message_being_read_stays_when_it_is_deleted_elsewhere_and_ones_own_reply_is_left(page, app, world):
    everything(page)
    lunch(page)                                          # Lin's, one's own reply, and Lin's answer, which is open
    here = turns(page).nth(2)
    expect(here.locator("iframe.rd-iframe")).to_be_visible()
    here.locator("iframe.rd-iframe").evaluate("(el) => { el.dataset.held = 'yes'; }")
    gone(world, "<lunch-1@lin.example.test>", "<lunch-3@lin.example.test>")
    until(page, lambda: app.work("reconcile", w.ADA) or turns(page).count() == 2, "the deleted message nobody opened stayed")
    expect(turns(page).nth(0)).to_have_attribute("data-folder", "Sent")
    expect(turns(page).nth(1)).to_have_class(OPEN)
    expect(turns(page).nth(1).locator("iframe.rd-iframe")).to_have_attribute("data-held", "yes")
    expect(turns(page).nth(1).get_by_role("note")).to_contain_text("Moved or deleted on another device")
    lands(app, world, "Re: Lunch on Thursday?", "moved", "<lunch-2@ada.example.test>")
    expect(turns(page)).to_have_count(3)
    expect(turns(page).nth(2)).not_to_have_class(OPEN)
    clean(page)


def test_a_message_filed_in_another_tab_while_it_is_read_keeps_its_place(page, app, world):
    everything(page)
    oldest = f"key={world.key('ada-inbox-01-lunch.eml')}&"
    # The other messages' bodies are read ahead, the oldest last: one asked for once it was filed would find no copy.
    with page.pw.expect_response(lambda answer: oldest in answer.url and "prefetch=1" in answer.url):
        lunch(page)
    here = turns(page).nth(2)
    expect(here.locator("iframe.rd-iframe")).to_be_visible()
    page.evaluate("""() => {
        window.skeletons = 0;
        new MutationObserver(() => { window.skeletons += document.querySelectorAll('#thread .tmsg.open .rd-skel').length; })
            .observe(document.querySelector('#reader'), {childList: true, subtree: true});
    }""")
    assert app.file("archive", world.whole(CONFIRM)).status == 200
    app.settle()
    expect(here).to_have_attribute("data-folder", "Archive")
    expect(here).to_have_class(OPEN)
    expect(here.locator("iframe.rd-iframe")).to_be_visible()
    assert page.evaluate("window.skeletons") == 0, "the message went while its new copy's body came"
    clean(page)


def test_mail_in_the_conversation_open_doesnt_pull_the_list_back_to_it(page, app, world):
    for i in range(40):
        world.server.deliver(w.ADA, "INBOX", w.variant(
            CONFIRM, Message_ID=f"<note-{i}@example.test>", Subject=f"Note {i}", In_Reply_To=f"<note-none-{i}@example.test>",
            References=f"<note-none-{i}@example.test>", Date=f"Sun, 01 Nov 2026 03:{i:02d}:00 +0000"))
    lands(app, world, "Cloth", "cloth-1")
    lands(app, world, "Re: Cloth", "cloth-2", "<cloth-1@example.test>", minute=1)
    everything(page)
    page.locator("#rows .row[data-key]").filter(has_text="Cloth").first.click()
    expect(turns(page)).to_have_count(2)
    note = page.locator("#rows .row[data-key]").filter(has_text="Note 20")
    note.evaluate("(el) => el.scrollIntoView({block: 'center'})")
    expect(note).to_be_in_viewport()
    lands(app, world, "Re: Cloth", "cloth-3", "<cloth-1@example.test>", minute=2)
    expect(turns(page)).to_have_count(3)
    page.heard_all_asked()
    expect(note).to_be_in_viewport()
    expect(page.locator("#rows .row[data-key]").first).not_to_be_in_viewport()
    clean(page)


@pytest.mark.parametrize("read", [True, False], ids=["read", "not read"])
@pytest.mark.parametrize("subject, latest", [("Re: Lunch on Thursday?", "<lunch-3@lin.example.test>"),
                                             ("Your receipt for order 1042", "<order-1042@thimble.example.test>")],
                         ids=["a conversation", "a message alone"])
def test_a_marked_conversation_stays_marked_as_mail_comes_in_it_and_is_filed_whole(page, app, world, subject, latest, read):
    everything(page)
    rows, count = page.locator("#rows .row[data-key]"), page.locator(".bulkbar .bcount")
    mark(rows.first)
    r = rows.filter(has_text=subject)
    if read:
        r.click()
        page.keyboard.press("x")
    else:
        mark(r)
    expect(count).to_have_text("2 selected")
    was = r.get_attribute("data-key")
    lands(app, world, f"Re: {subject}", "came", latest)
    expect(r).not_to_have_attribute("data-key", was)                     # its row is what came's now
    expect(r).to_have_attribute("aria-checked", "true")
    expect(count).to_have_text("2 selected")
    if read:
        page.keyboard.press("x")                                         # and what is read is that row's still
        expect(r).to_have_attribute("aria-checked", "false")
        expect(count).to_have_text("1 selected")
        page.keyboard.press("x")
        expect(count).to_have_text("2 selected")
    page.keyboard.press("e")
    expect(page.locator("#toast")).to_have_text("Archived 2")
    expect(r).to_have_count(0)
    if read:
        expect(page.locator(".rd-subj")).not_to_contain_text(subject)    # the reader goes on from it
    for mid in (latest, "<came@example.test>"):
        until(page, lambda: [box for _, box, _, _ in world.where_id(mid)] == ["Archive"], f"{mid} was left where it was")
    clean(page)


def test_back_after_mail_came_while_a_reply_was_written_goes_back_to_the_list(page, app, world):
    everything(page)
    lunch(page)
    page.keyboard.press("r")
    expect(page.locator("#cmpBody")).to_be_visible()
    lands(app, world, "Re: Lunch on Thursday?", "moved", "<lunch-3@lin.example.test>")
    expect(turns(page)).to_have_count(4)
    page.keyboard.press("Escape")
    expect(page.locator("#cmpBody")).to_have_count(0)
    expect(turns(page)).to_have_count(4)
    page.go_back()
    expect(turns(page)).to_have_count(0)
    clean(page)


def test_a_conversation_the_server_has_no_more_of_stays_as_it_was_read(page, app, world):
    lands(app, world, "Cloth", "cloth-1")
    lands(app, world, "Re: Cloth", "cloth-2", "<cloth-1@example.test>", minute=1)
    everything(page)
    r = page.locator("#rows .row[data-key]").filter(has_text="Cloth")
    r.first.click()
    expect(turns(page)).to_have_count(2)
    expect(turns(page).nth(1).locator("iframe.rd-iframe")).to_be_visible()
    gone(world, "<cloth-1@example.test>", "<cloth-2@example.test>")
    until(page, lambda: app.work("reconcile", w.ADA) or r.count() == 0, "the conversation deleted elsewhere stayed in the list")
    expect(turns(page)).to_have_count(2)
    expect(turns(page).nth(1).locator("iframe.rd-iframe")).to_be_visible()
    clean(page)


def test_a_conversation_marked_unread_and_opened_again_is_read_again(page, app, world):
    everything(page)
    lunch(page)
    app.settle()
    with page.pw.expect_response(re.compile(r"/api/thread\?")):              # read again, it says what was opened is read
        lands(app, world, "Something else", "else")
    page.heard_all_asked()
    page.keyboard.press("k")
    expect(turns(page)).to_have_count(0)
    assert app.flag("seen", world.copy(CONFIRM), on=False).status == 200     # on the phone, say
    app.settle()
    with page.expect_command("opened"):
        lunch(page)
    clean(page)


def test_dates_found_in_a_conversation_stay_with_what_was_typed_as_mail_arrives_in_it(page, app, world, ai):
    ai.queue(fa.answer({"events": [], "tasks": [{"title": "Book a table", "due": "2026-11-09"}]}))
    everything(page)
    lunch(page)
    page.locator('[data-tca="extract"]').click()
    title = page.locator('[data-suggestion="task"]').get_by_label("Title")
    title.fill("Book the window table")
    lands(app, world, "Re: Lunch on Thursday?", "moved", "<lunch-3@lin.example.test>")
    expect(turns(page)).to_have_count(4)
    expect(title).to_have_value("Book the window table")
    page.get_by_role("button", name="Add to tasks").click()
    expect(page.locator("#toast")).to_have_text("Added to your tasks")
    clean(page)


def test_back_after_a_draft_was_saved_in_the_composer_leaves_it(page, app, world):
    page.goto(f"/m/{w.BEA.replace('@', '%40')}/INBOX")
    page.locator('#folderrail .frow[data-folder="Drafts"]').first.click()
    expect(page.locator("#listTitle")).to_have_text("Drafts")
    page.locator("#rows .row").filter(has_text="Contract draft v2").click()
    page.locator('#reader [data-ca="edit"]').click()
    old = page.locator("#rows .row").first.get_attribute("data-key")
    page.locator("#cmpBody").press("End")
    page.keyboard.type(" And one more thing.")
    page.keyboard.press("Control+s")
    expect(page.locator(f'#rows .row[data-key="{old}"]')).to_have_count(0)      # saved again: another copy
    page.keyboard.press("Escape")
    expect(page.locator("#cmpBody")).to_have_count(0)
    app.settle()
    expect(page.locator("#rows .row").first).to_have_attribute("aria-selected", "true")
    page.go_back()
    expect(page.locator("#listTitle")).not_to_have_text("Drafts")
    clean(page)


def test_a_conversations_message_marked_unread_from_its_row_stays_so_while_it_is_open(page, app, world):
    everything(page)
    r = lunch(page)
    app.settle()
    r.hover()
    with page.expect_command("flag"):
        r.locator('.ract[data-racts="seen"]').click()
    asked = page.commands("opened")
    app.work("sync", w.ADA, "INBOX")
    app.settle()
    page.heard_all_asked()
    assert asked == [], "marked read again"
    expect(r).to_have_class(re.compile(r"\bunread\b"))
    clean(page)

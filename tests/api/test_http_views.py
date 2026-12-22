"""A folder, and every account's Inbox as one, held over HTTP as the core's views (`mm_app::view`, #90): the mail the
database holds there, newest first, a row a message or a conversation, each as the contract's row, which the golden file
pins.

A view keeps the order it opened with, so mail that lands moves none of its rows, and it sends only the rows its shell
lacks of those shown and a page of 50 on each side. Hearing a change, it sends what moved and what is new. A tab of an
Inbox holds the rows that fit it, and the row open in the reader though it no longer does. A view let go, or past the 16
an App holds, is not found, and one of more rows than a screen shows is refused. What a call's body has to be is
test_http_request_bodies.py's."""
import pytest

import problems
import stored as store
from contract import HeldList, keys, sent
from fixtures import world as w

CONFIRM = "ada-inbox-02-lunch-confirm.eml"
INVITE = "ada-inbox-06-outlook-invite.eml"
INBOX = {"account": w.ADA, "folder": "INBOX"}
by_row = pytest.mark.parametrize("grouped", [False, True], ids=["messages", "conversations"])


def delivered(*accounts, grouped=False):
    """The Inbox of these accounts as the database holds it, newest first: each message's key, and whether it is unread;
    or `grouped`, each conversation's by its latest message, unread where any of it is."""
    rows = store.q("SELECT message_key AS key, account, thread_id, seen FROM messages WHERE folder='INBOX' "
                   "AND pending_removal IS NULL ORDER BY ts DESC, pk DESC")
    lists = {}
    for row in (row for row in rows if row["account"] in accounts):
        conversation = (row["account"], row["thread_id"]) if grouped else row["key"]
        latest = lists.setdefault(conversation, {"key": row["key"], "unread": False})
        latest["unread"] |= not row["seen"]
    return list(lists.values())


def apart(world, tag, n):
    """`n` more messages in Ada's Inbox, each a conversation of its own, synced as one: the last lists first."""
    for i in range(n):
        world.server.deliver(w.ADA, "INBOX", w.variant(
            CONFIRM, Message_ID=f"<{tag}-{i}@example.test>", Subject=f"{tag} {i}",
            In_Reply_To=f"<{tag}-none-{i}@example.test>", References=f"<{tag}-none-{i}@example.test>"))
    world.sync(w.ADA, "INBOX")


def answers(world, *rows):
    """A message, newer than any other, that answers these of `apart`'s, so their conversations are one."""
    ids = [f"<{row['subject'].replace(' ', '-')}@example.test>" for row in rows]
    world.deliver(w.ADA, "INBOX", w.variant(CONFIRM, Message_ID="<answer@example.test>", Subject="An answer",
                                            Date="Mon, 02 Nov 2026 11:00:00 +0000", In_Reply_To=ids[0],
                                            References=" ".join(ids)))


def shown(held, first, count):
    """What a window of the list is answered, for one that may not be found."""
    return held.app.post("/api/view/show", {"view": held.view, "shown": {"first": first, "count": count}})


# -- what a list holds -------------------------------------------------------------------------------------------------

def test_each_row_is_the_contracts(app, golden):
    """Every field of a message's row and of a conversation's, in an Inbox and in a person's own mail."""
    golden.note("every Inbox", app.rows("inboxes"))
    golden.note("Ada's Inbox, by conversation", app.folder(w.ADA, grouped=True))
    golden.note("Ada's Sent", app.folder(w.ADA, "Sent"))


@by_row
def test_a_list_holds_the_mail_delivered_the_newest_first(app, grouped):
    ada = HeldList(app, "folder", **INBOX, grouped=grouped, count=20)
    assert (ada.batch["total"], ada.batch["held_first"], ada.batch["held_count"]) == (len(ada.rows), 0, len(ada.rows))
    assert keys(ada.rows) == keys(delivered(w.ADA, grouped=grouped))
    every = HeldList(app, "inboxes", grouped=grouped)
    assert keys(every.rows) == keys(delivered(w.ADA, w.BEA, w.CY, grouped=grouped))


def test_a_long_messages_snippet_is_cut_alike_in_a_folder_and_in_a_search(app, world):
    text = " ".join(f"word{i}" for i in range(80))
    world.deliver(w.ADA, "INBOX", (
        "From: Cy Example <cy@example.test>\r\nTo: Ada <ada@example.test>\r\nSubject: A long note\r\n"
        "Message-ID: <long@example.test>\r\nDate: Sun, 01 Nov 2026 10:00:00 +0000\r\n"
        f"Content-Type: text/plain; charset=utf-8\r\n\r\n{text}\r\n").encode())
    [listed] = [row for row in app.folder(w.ADA) if row["subject"] == "A long note"]
    [found] = app.search('subject:"A long note"')
    assert listed["snippet"] == found["snippet"] == text[:200]


# -- the rows sent, in the order it opened with ------------------------------------------------------------------------

def test_only_the_rows_a_shell_lacks_are_sent(app, world):
    apart(world, "held", 160)
    held = HeldList(app, "folder", **INBOX, count=20)
    assert (held.batch["held_first"], held.batch["held_count"]) == (0, 100)
    assert held.show(10, 20) is None                                        # inside the pages held
    batch = held.show(50, 20)
    assert (batch["held_first"], batch["held_count"]) == (0, 150)
    assert [(run["first"], len(run["rows"])) for run in batch["ranges"]] == [(100, 50)]
    assert keys(held.rows) == keys(delivered(w.ADA)[:150])


@by_row
@pytest.mark.parametrize("kind, named_by", [("folder", INBOX), ("inboxes", {})], ids=["folder", "inboxes"])
def test_mail_that_lands_while_a_view_is_held_moves_none_of_its_rows(app, world, kind, named_by, grouped):
    apart(world, "held", 160)
    accounts = [w.ADA] if kind == "folder" else [w.ADA, w.BEA, w.CY]
    before = keys(delivered(*accounts, grouped=grouped))
    held = HeldList(app, kind, **named_by, grouped=grouped, count=20)
    apart(world, "late", 3)
    held.show(50, 20)
    assert held.total == len(before) and keys(held.rows) == before[:150]


def test_a_conversation_mail_lands_in_keeps_its_place_and_shows_the_mail_that_landed(app, world):
    apart(world, "held", 160)
    grown = app.folder(w.ADA, grouped=True)[120]
    held = HeldList(app, "folder", **INBOX, grouped=True, count=20)
    answers(world, grown)
    held.show(100, 30)
    row = held.at[120]
    assert (row["thread"], row["count"], row["subject"]) == (grown["thread"], 2, "An answer")
    assert row == app.folder(w.ADA, grouped=True)[0]                         # and a list opened after puts it first


def test_a_window_holding_a_conversation_joined_to_another_is_not_found_and_the_list_opens_again(app, world):
    apart(world, "held", 160)
    before = app.folder(w.ADA, grouped=True)
    held = HeldList(app, "folder", **INBOX, grouped=True, count=20)
    answers(world, before[120], before[130])
    assert shown(held, 100, 30).status == 404
    again = HeldList(app, "folder", **INBOX, grouped=True, count=20)
    assert again.total == len(before) - 1 and (again.at[0]["subject"], again.at[0]["count"]) == ("An answer", 3)


@by_row
def test_a_window_holding_a_row_the_list_lost_is_not_found_and_the_list_opens_again_without_it(app, world, grouped):
    apart(world, "held", 160)
    held = HeldList(app, "folder", **INBOX, grouped=grouped, first=100, count=30)
    before, gone = held.total, held.at[120]
    held.show(0, 20)
    assert app.command("mute", gone).status == 200
    assert shown(held, 50, 20).status == 404
    again = app.folder(w.ADA, grouped=grouped)
    assert len(again) == before - 1 and gone["key"] not in keys(again)


# -- a change heard ----------------------------------------------------------------------------------------------------
# What a view holds once it heard is what a list opened then does. Over 250 rows, so that a window's pages are whole.

LONG = 260


@by_row
@pytest.mark.parametrize("kind, named_by", [("folder", INBOX), ("inboxes", {})], ids=["folder", "inboxes"])
def test_mail_that_lands_is_heard_as_the_rows_held_moved_down_and_only_the_new_ones_sent(app, world, kind, named_by,
                                                                                         grouped):
    apart(world, "held", LONG)
    held = HeldList(app, kind, **named_by, grouped=grouped, count=20)
    apart(world, "late", 3)
    batch = held.hear()
    assert [row["subject"] for _, row in sorted(sent(batch).items())] == ["late 2", "late 1", "late 0"]
    assert sum(run["count"] for run in batch["moved"]) == 97 and any(run["to"] > run["from"] for run in batch["moved"])
    new = app.rows(kind, **named_by, grouped=grouped)
    assert held.holds(new)
    held.show(50, 20)                                                   # and further down it holds the new list
    assert held.holds(new) and len(held.rows) == 150


def test_a_row_read_elsewhere_is_the_only_row_sent(app, world):
    apart(world, "held", LONG)
    held = HeldList(app, "folder", **INBOX, first=100, count=30)
    read = held.at[120]
    assert read["unread"] and app.flag("seen", read).status == 200
    batch = held.hear()
    assert sent(batch) == {120: {**read, "unread": False}}
    assert batch["moved"] == [{"from": 50, "to": 50, "count": 70}, {"from": 121, "to": 121, "count": 79}]
    assert held.holds(app.folder(w.ADA))


@by_row
def test_a_row_the_list_lost_is_let_go_once_heard_and_its_windows_are_found_again(app, world, grouped):
    apart(world, "held", LONG)
    held = HeldList(app, "folder", **INBOX, grouped=grouped, first=100, count=30)
    gone = held.at[120]
    assert app.command("mute", gone).status == 200
    batch = held.hear()
    assert batch["moved"] == [{"from": 50, "to": 50, "count": 70}, {"from": 121, "to": 120, "count": 79}]
    assert list(sent(batch)) == [199]                                 # the row after the pages held, moved up into them
    new = app.folder(w.ADA, grouped=grouped)
    assert held.holds(new) and gone["key"] not in keys(new)
    held.show(0, 20)
    assert held.holds(new) and min(held.at) == 0


def test_conversations_an_answer_joins_are_heard_as_one(app, world):
    apart(world, "held", LONG)
    held = HeldList(app, "folder", **INBOX, grouped=True, first=100, count=30)
    before = held.total
    answers(world, held.at[120], held.at[130])
    held.hear()
    new = app.folder(w.ADA, grouped=True)
    assert held.total == before - 1 and held.holds(new)
    held.show(0, 20)
    assert held.holds(new) and held.at[0]["count"] == 3


def test_a_list_as_it_was_is_heard_as_nothing_moved(app):
    assert HeldList(app, "folder", **INBOX).hear() is None


# -- an Inbox's tabs ---------------------------------------------------------------------------------------------------

def needing(app, world):
    """CONFIRM needs you by the step its verdict wrote, INVITE by its importance."""
    with app.stopped(), store.write() as c:
        for name, importance, action in ((CONFIRM, 1, "Confirm the table for four"), (INVITE, 5, "")):
            store.save_summary(c, world.pk(name), "A summary.", importance, "info", action, "stub",
                               "2026-11-02T11:00:00+00:00")


@by_row
def test_a_tab_holds_only_the_rows_that_fit_it_in_the_lists_order_and_counts_every_tab(app, world, grouped):
    needing(app, world)
    whole = delivered(w.ADA, grouped=grouped)
    fits = {"everything": keys(whole), "needs_you": [world.key(INVITE), world.key(CONFIRM)],
            "unread": keys(row for row in whole if row["unread"])}
    for only, listed in fits.items():
        tab = HeldList(app, "folder", **INBOX, grouped=grouped, only=only)
        assert keys(tab.rows) == listed, only
        assert tab.counts == {name: len(rows) for name, rows in fits.items()}, only
    assert HeldList(app, "folder", **INBOX, grouped=grouped).counts is None          # no tab, nothing counted


def test_every_accounts_inbox_holds_a_tab_too(app):
    unread = keys(row for row in delivered(w.ADA, w.BEA, w.CY) if row["unread"])
    assert keys(app.rows("inboxes", only="unread")) == unread


@by_row
def test_the_row_open_in_the_reader_keeps_its_place_in_a_tab_it_no_longer_fits(app, grouped):
    whole = delivered(w.ADA, grouped=grouped)
    read = next(row for row in app.folder(w.ADA, grouped=grouped) if not row["unread"])
    tab = HeldList(app, "folder", **INBOX, grouped=grouped, only="unread", keep=read)
    assert keys(tab.rows) == keys(row for row in whole if row["unread"] or row["key"] == read["key"])
    assert tab.counts["unread"] == tab.total - 1                            # as the tab counts, the one kept left out


def test_a_message_open_in_the_reader_that_fits_its_tab_is_held_once(app):
    unread = keys(row for row in delivered(w.ADA) if row["unread"])
    [last] = [row for row in app.folder(w.ADA) if row["key"] == unread[-1]]
    assert keys(HeldList(app, "folder", **INBOX, only="unread", keep=last).rows) == unread


def test_a_tab_hears_a_row_leave_it_and_every_tabs_count(app):
    tab = HeldList(app, "folder", **INBOX, only="unread")
    before, counts, read = keys(tab.rows), tab.counts, tab.rows[2]
    assert app.flag("seen", read).status == 200
    tab.hear()
    assert keys(tab.rows) == [key for key in before if key != read["key"]]
    assert tab.counts == {**counts, "unread": counts["unread"] - 1}


def test_a_tab_hears_the_message_open_in_the_reader_stay_until_the_reader_moves_on(app):
    first, then, *_ = HeldList(app, "folder", **INBOX, only="unread").rows
    tab = HeldList(app, "folder", **INBOX, only="unread", keep=first)
    unread = keys(tab.rows)
    assert app.flag("seen", first).status == 200
    assert sent(tab.hear(first)) == {0: {**first, "unread": False}} and keys(tab.rows) == unread
    # The reader moves on to the next, which is read in its turn.
    assert app.flag("seen", then).status == 200
    tab.hear(then)
    assert keys(tab.rows) == unread[1:] and not tab.rows[0]["unread"]
    # And it is closed: nothing is held for it.
    tab.hear()
    assert keys(tab.rows) == unread[2:]


# -- how the folder's own read went ------------------------------------------------------------------------------------

def naming(folder):
    """A fault's `when`: an IMAP command whose arguments name `folder`."""
    return lambda args: any(folder in arg for arg in args)


def test_a_view_says_how_the_read_of_its_folder_went(app, world):
    assert HeldList(app, "folder", **INBOX).sync == "done"
    world.server.fail("EXAMINE", user=w.ADA, when=naming("Junk"))
    assert HeldList(app, "folder", account=w.ADA, folder="Junk").sync == "failed"


@pytest.mark.parametrize("folder, said", [("Junk", "syncing"), ("Archive", "catching_up")])
def test_a_view_opened_while_its_folder_is_read_says_whether_its_mail_was_read_before(app, world, folder, said):
    """Junk was never read, and Archive's mail was, though not since the server started."""
    world.server.hold("EXAMINE", user=w.ADA, when=naming(folder))
    try:
        assert HeldList(app, "folder", account=w.ADA, folder=folder).sync == said
    finally:
        world.server.let_go()
        app.settle()


# -- a view let go -----------------------------------------------------------------------------------------------------

def test_a_view_let_go_is_not_found(app):
    held = HeldList(app, "folder", **INBOX)
    held.close()
    assert shown(held, 0, 10).status == 404
    for call in ("hear", "close"):
        assert app.post(f"/api/view/{call}", {"view": held.view}).status == 404, call


def test_a_view_from_before_the_server_started_again_is_not_found(app):
    before = HeldList(app, "folder", **INBOX)
    app.restart()
    after = [HeldList(app, "folder", account=w.ADA, folder="Archive").view for _ in range(3)]
    assert before.view not in after and shown(before, 0, 10).status == 404


def test_an_app_holds_the_last_16_views_and_lets_the_oldest_go(app):
    first, second, *others = [HeldList(app, "folder", **INBOX) for _ in range(17)]
    assert len({held.view for held in (first, second, *others)}) == 17
    assert shown(first, 0, 10).status == 404 and shown(second, 0, 10).status == 200


# -- refused -----------------------------------------------------------------------------------------------------------

@pytest.mark.parametrize("kind, named_by, detail", [
    ("inboxes", {"count": 501}, "Show fewer rows at once."),
    ("folder", {"account": "", "folder": "INBOX"}, "bad request"),
])
def test_a_list_that_cant_be_held_is_refused(app, kind, named_by, detail):
    r = app.open(kind, **named_by)
    assert (r.status, r.json) == (400, problems.refused(detail))

"""The page's lists held as the core's views, over HTTP (`/api/view/open`, `/api/view/visible`, `/api/view/close`): a
folder of one account or every account's Inbox, its rows those its route lists, each as the contract's row
(`mm_app::MessageRow`, which `as_row` says a route's row as), in the order they had as it opened (mail
that lands while it is held moves none, and a window holding a row the list no longer has is not found); the rows shown
and a page of 50 on each side held, and only those the page lacks sent; how its folder's sync went as it opened; a view let go,
past the 16 an App holds or from before the server started again, not found; and a window that asks too much, a view
that isn't a folder or a body that names no list, refused."""
from urllib.parse import quote

import pytest

from fixtures import world as w
import stored as store


def as_row(item):
    """A route's row as the contract's row (`mm_app::MessageRow`) says the same copy: what a held list sends."""
    return {
        "key": item["key"], "account": item["account"], "folder": item["folder"], "uid": item["uid"],
        "sender": (item["from_name"] or "").strip() or (item["from_addr"] or "").strip(),
        "sender_address": (item["from_addr"] or "").strip(),
        "sent_to": [{"name": p["name"], "address": p["addr"]} for p in item["sent_to"]], "sent_to_more": item["sent_to_more"],
        "subject": item["subject"], "snippet": " ".join(item["snippet"].split()), "date": item["ts"] or 0,
        "when": item["when"], "unread": not item["seen"], "flagged": item["flagged"], "attachment": item["has_attach"],
        "junk": item["is_junk"], "thread": item["thread_id"] or "", "count": item.get("count", 1),
        "thread_count": item.get("thread_count") or item.get("count", 1), "needs_you": item["needs_you"],
        "reply_worthy": item["reply_worthy"], "action": item["action"].strip(), "summary": item["summary"],
        "bucket": item["bucket"] or None,
    }


def as_rows(answer):
    """A list route's answer, its rows as the contract's."""
    return {**answer, "items": [as_row(item) for item in answer["items"]]}


def listed(app, account, folder, grouped=False):
    """A folder's rows as its route lists them, each as the contract's row."""
    group = "&group=thread" if grouped else ""
    return as_rows(app.get(f"/api/messages?account={account}&folder={quote(folder)}&limit=500{group}").json)


def inboxes(app):
    """Every account's Inbox as its route lists it, each row as the contract's."""
    return as_rows(app.get("/api/inboxes?limit=500").json)


def opened(app, **body):
    r = app.post("/api/view/open", body)
    assert r.status == 200, r.json
    return r.json


def rows_of(batch):
    """A batch's rows by their place in the list."""
    return {r["first"] + i: row for r in batch["ranges"] for i, row in enumerate(r["rows"])}


def many(world, n):
    """`n` more messages in Ada's Inbox, synced as one."""
    for i in range(n):
        world.server.deliver(w.ADA, "INBOX", w.variant("ada-inbox-02-lunch-confirm.eml", Message_ID=f"<view-{i}@example.test>",
                                                       Subject=f"Lunch {i}"))
    world.sync(w.ADA, "INBOX")


@pytest.mark.parametrize("grouped", [False, True])
def test_a_folders_view_holds_the_rows_its_route_lists_in_its_order(app, world, grouped):
    route = listed(app, w.ADA, "INBOX", grouped)
    view = opened(app, list="folder", account=w.ADA, folder="INBOX", grouped=grouped, first=0, count=20)
    assert view["total"] == route["total"] > 0
    batch = view["batch"]
    assert (batch["total"], batch["held_first"], batch["held_count"]) == (route["total"], 0, route["total"])
    assert [rows_of(batch)[i] for i in range(route["total"])] == route["items"]


def test_every_accounts_inbox_is_a_view_too(app):
    route = inboxes(app)
    view = opened(app, list="inboxes", first=0, count=20)
    assert {r["account"] for r in route["items"]} >= {w.ADA, w.BEA}
    assert [rows_of(view["batch"])[i] for i in range(route["total"])] == route["items"]


def test_a_held_lists_snippet_is_as_long_as_its_routes(app, world):
    """A long message's snippet reads the same in a held list as in its route's rows and a search's, not cut shorter."""
    body = " ".join(f"word{i}" for i in range(80))
    world.server.deliver(w.ADA, "INBOX", (
        "From: Cy Example <cy@example.test>\r\nTo: Ada <ada@example.test>\r\nSubject: A long note\r\n"
        "Message-ID: <long-snippet@example.test>\r\nDate: Sun, 01 Nov 2026 10:00:00 +0000\r\n"
        "Content-Type: text/plain; charset=utf-8\r\n\r\n" + body + "\r\n").encode())
    world.sync(w.ADA, "INBOX")
    route = app.get(f"/api/messages?account={w.ADA}&folder=INBOX&limit=500").json
    item = next(i for i in route["items"] if i["subject"] == "A long note")
    assert len(item["snippet"]) > 140
    view = opened(app, list="folder", account=w.ADA, folder="INBOX", first=0, count=route["total"])
    row = next(r for r in rows_of(view["batch"]).values() if r["key"] == item["key"])
    assert row["snippet"] == item["snippet"]


def test_a_view_opened_without_a_window_sends_nothing_until_the_page_says_what_it_shows(app):
    view = opened(app, list="folder", account=w.ADA, folder="INBOX")
    assert "batch" not in view
    shown = app.post("/api/view/visible", {"view": view["view"], "first": 0, "count": 10}).json
    assert shown["batch"]["held_first"] == 0 and rows_of(shown["batch"])


def test_only_the_rows_the_page_lacks_are_sent(app, world):
    many(world, 160)
    route = listed(app, w.ADA, "INBOX")
    view = opened(app, list="folder", account=w.ADA, folder="INBOX", first=0, count=20)
    assert (view["batch"]["held_first"], view["batch"]["held_count"]) == (0, 100)
    visible = lambda first, count: app.post("/api/view/visible", {"view": view["view"], "first": first, "count": count}).json
    assert visible(10, 20) == {"ok": True, "batch": None}         # inside the held pages: nothing new
    batch = visible(50, 20)["batch"]
    assert (batch["held_first"], batch["held_count"]) == (0, 150)
    assert [(r["first"], len(r["rows"])) for r in batch["ranges"]] == [(100, 50)]
    assert [rows_of(batch)[i] for i in range(100, 150)] == route["items"][100:150]


def apart(world, tag, n):
    """`n` more messages in Ada's Inbox, each a conversation of its own, synced as one. The newest lists first."""
    for i in range(n):
        world.server.deliver(w.ADA, "INBOX", w.variant(
            "ada-inbox-02-lunch-confirm.eml", Message_ID=f"<{tag}-{i}@example.test>", Subject=f"{tag} {i}",
            In_Reply_To=f"<{tag}-none-{i}@example.test>", References=f"<{tag}-none-{i}@example.test>"))
    world.sync(w.ADA, "INBOX")


def window(app, view, first, count):
    r = app.post("/api/view/visible", {"view": view["view"], "first": first, "count": count})
    assert r.status == 200, r.json
    return r.json["batch"]


@pytest.mark.parametrize("grouped", [False, True])
def test_mail_that_lands_while_a_view_is_held_moves_none_of_its_rows(app, world, grouped):
    apart(world, "held", 160)
    before = listed(app, w.ADA, "INBOX", grouped)
    view = opened(app, list="folder", account=w.ADA, folder="INBOX", grouped=grouped, first=0, count=20)
    apart(world, "late", 3)
    assert listed(app, w.ADA, "INBOX", grouped)["total"] == before["total"] + 3     # its route lists them
    batch = window(app, view, 50, 20)
    assert batch["total"] == view["total"] == before["total"]
    assert [rows_of(batch)[i] for i in range(100, 150)] == before["items"][100:150]


def test_every_accounts_inbox_held_moves_none_of_its_rows_as_mail_lands(app, world):
    apart(world, "held", 160)
    before = inboxes(app)
    view = opened(app, list="inboxes", first=0, count=20)
    apart(world, "late", 3)
    batch = window(app, view, 50, 20)
    assert batch["total"] == before["total"]
    assert [rows_of(batch)[i] for i in range(100, 150)] == before["items"][100:150]


def test_a_conversation_mail_lands_in_keeps_its_place_and_shows_what_it_holds_now(app, world):
    apart(world, "held", 160)
    before = listed(app, w.ADA, "INBOX", grouped=True)
    at = before["items"][120]
    view = opened(app, list="folder", account=w.ADA, folder="INBOX", grouped=True, first=0, count=20)
    i = at["subject"].split()[1]
    world.deliver(w.ADA, "INBOX", w.variant(
        "ada-inbox-02-lunch-confirm.eml", Message_ID="<held-reply@example.test>", Subject=f"Re: {at['subject']}",
        Date="Mon, 02 Nov 2026 04:00:00 +0000", In_Reply_To=f"<held-{i}@example.test>", References=f"<held-none-{i}@example.test> <held-{i}@example.test>"))
    now = listed(app, w.ADA, "INBOX", grouped=True)
    assert now["items"][0]["thread"] == at["thread"] and now["total"] == before["total"]  # its route lists it first
    row = rows_of(window(app, view, 100, 30))[120]
    assert row == now["items"][0]                       # as it stands now, at the place it had
    assert (row["count"], row["subject"]) == (2, f"Re: {at['subject']}")


def test_a_window_holding_a_conversation_arriving_mail_joins_to_another_is_not_found_and_the_list_opens_again(app, world):
    apart(world, "held", 160)
    before = listed(app, w.ADA, "INBOX", grouped=True)
    one, other = before["items"][120], before["items"][130]
    view = opened(app, list="folder", account=w.ADA, folder="INBOX", grouped=True, first=0, count=20)
    i, j = one["subject"].split()[1], other["subject"].split()[1]
    world.deliver(w.ADA, "INBOX", w.variant(
        "ada-inbox-02-lunch-confirm.eml", Message_ID="<held-both@example.test>", Subject="Re: both",
        Date="Mon, 02 Nov 2026 04:00:00 +0000", In_Reply_To=f"<held-{i}@example.test>",
        References=f"<held-{j}@example.test> <held-{i}@example.test>"))
    now = listed(app, w.ADA, "INBOX", grouped=True)
    assert now["total"] == before["total"] - 1 and now["items"][0]["count"] == 3     # the two are one now
    assert app.post("/api/view/visible", {"view": view["view"], "first": 100, "count": 30}).status == 404
    again = opened(app, list="folder", account=w.ADA, folder="INBOX", grouped=True, first=0, count=20)
    assert again["total"] == now["total"] and rows_of(again["batch"])[0] == now["items"][0]


@pytest.mark.parametrize("grouped", [False, True])
def test_a_window_holding_a_row_the_list_no_longer_has_is_not_found_and_the_list_opens_again_without_it(app, world, grouped):
    apart(world, "held", 160)
    before = listed(app, w.ADA, "INBOX", grouped)
    gone = before["items"][120]
    view = opened(app, list="folder", account=w.ADA, folder="INBOX", grouped=grouped, first=0, count=20)
    assert app.post("/api/mute", {k: gone[k] for k in ("key", "folder", "uid")}).status == 200
    assert app.post("/api/view/visible", {"view": view["view"], "first": 50, "count": 20}).status == 404
    again = opened(app, list="folder", account=w.ADA, folder="INBOX", grouped=grouped, first=100, count=30)
    assert again["total"] == before["total"] - 1
    assert gone not in rows_of(again["batch"]).values()


# -- a change heard (`/api/view/changed`) --------------------------------------------------------------------------------

def heard(app, view, keep=None):
    r = app.post("/api/view/changed", {"view": view["view"], **({"keep": keep} if keep else {})})
    assert r.status == 200, r.json
    return r.json


class Page:
    """What a page holds of a view, by place, taking each batch as listView.ts does: a change's moved runs carried to
    their new places and every other row let go, then the rows sent, all held to the batch's range."""

    def __init__(self, view):
        self.view, self.rows = view, {}
        self.take(view["batch"])

    def take(self, batch):
        if batch is None:
            return
        if batch.get("moved") is not None:
            self.rows = {m["to"] + i: self.rows[m["from"] + i] for m in batch["moved"] for i in range(m["count"])}
        self.rows.update(rows_of(batch))
        first, end = batch["held_first"], batch["held_first"] + batch["held_count"]
        self.rows = {at: row for at, row in self.rows.items() if first <= at < end}
        assert sorted(self.rows) == list(range(first, end)), "the page lacks a row it is to hold"
        self.total = batch["total"]

    def shown(self, app, first, count):
        self.take(window(app, self.view, first, count))

    def hears(self, app, keep=None):
        said = heard(app, self.view, keep)
        self.take(said["batch"])
        return said

    def holds(self, items):
        """Whether what the page holds is `items` where it holds them, the list's route's rows now."""
        return self.total == len(items) and all(row == items[at] for at, row in self.rows.items())


def sent(batch):
    """The rows a batch carries, by their place."""
    return rows_of(batch)


# Each of these lists holds over 250 rows, so a window's held pages are whole.
LONG = 260


@pytest.mark.parametrize("grouped", [False, True])
def test_mail_that_lands_is_heard_as_the_rows_held_moved_down_and_only_the_new_rows_sent(app, world, grouped):
    apart(world, "held", LONG)
    page = Page(opened(app, list="folder", account=w.ADA, folder="INBOX", grouped=grouped, first=0, count=20))
    apart(world, "late", 3)
    batch = page.hears(app)["batch"]
    now = listed(app, w.ADA, "INBOX", grouped)["items"]
    landed = [at for at, row in enumerate(now) if row["subject"].startswith("late ")]
    assert sorted(sent(batch)) == landed and len(landed) == 3
    assert sum(m["count"] for m in batch["moved"]) == 97 and any(m["to"] > m["from"] for m in batch["moved"])
    assert page.holds(now)
    page.shown(app, 50, 20)                                       # what it lacks further down is of the list now
    assert page.holds(now) and len(page.rows) == 150


def test_every_accounts_inbox_hears_mail_land_too(app, world):
    apart(world, "held", LONG)
    page = Page(opened(app, list="inboxes", first=0, count=20))
    apart(world, "late", 3)
    batch = page.hears(app)["batch"]
    now = inboxes(app)["items"]
    assert len(sent(batch)) == 3 and page.holds(now)


def test_a_row_read_elsewhere_is_the_only_row_sent(app, world):
    apart(world, "held", LONG)
    before = listed(app, w.ADA, "INBOX")
    page = Page(opened(app, list="folder", account=w.ADA, folder="INBOX", first=100, count=30))
    read = before["items"][120]
    assert read["unread"]
    assert app.post("/api/seen", {**{k: read[k] for k in ("key", "folder", "uid")}, "seen": True}).status == 200
    batch = page.hears(app)["batch"]
    assert list(sent(batch)) == [120] and batch["moved"] == [{"from": 50, "to": 50, "count": 70},
                                                             {"from": 121, "to": 121, "count": 79}]
    assert not page.rows[120]["unread"] and page.rows[120]["key"] == read["key"]
    assert page.holds(listed(app, w.ADA, "INBOX")["items"])


@pytest.mark.parametrize("grouped", [False, True])
def test_a_row_the_list_no_longer_has_is_let_go_once_heard_and_its_windows_are_found_again(app, world, grouped):
    apart(world, "held", LONG)
    before = listed(app, w.ADA, "INBOX", grouped)
    gone = before["items"][120]
    page = Page(opened(app, list="folder", account=w.ADA, folder="INBOX", grouped=grouped, first=100, count=30))
    assert app.post("/api/mute", {k: gone[k] for k in ("key", "folder", "uid")}).status == 200
    batch = page.hears(app)["batch"]
    assert batch["moved"] == [{"from": 50, "to": 50, "count": 70}, {"from": 121, "to": 120, "count": 79}]
    assert list(sent(batch)) == [199]                             # the row after the held pages, moved up into them
    now = listed(app, w.ADA, "INBOX", grouped)["items"]
    assert gone not in page.rows.values() and page.holds(now)
    page.shown(app, 0, 20)
    assert page.holds(now) and min(page.rows) == 0


def test_conversations_arriving_mail_joins_are_heard_as_one(app, world):
    apart(world, "held", LONG)
    before = listed(app, w.ADA, "INBOX", grouped=True)
    one, other = before["items"][120], before["items"][130]
    page = Page(opened(app, list="folder", account=w.ADA, folder="INBOX", grouped=True, first=100, count=30))
    i, j = one["subject"].split()[1], other["subject"].split()[1]
    world.deliver(w.ADA, "INBOX", w.variant(
        "ada-inbox-02-lunch-confirm.eml", Message_ID="<held-both@example.test>", Subject="Re: both",
        Date="Mon, 02 Nov 2026 04:00:00 +0000", In_Reply_To=f"<held-{i}@example.test>",
        References=f"<held-{j}@example.test> <held-{i}@example.test>"))
    page.hears(app)
    now = listed(app, w.ADA, "INBOX", grouped=True)["items"]
    assert len(now) == before["total"] - 1 and page.holds(now)
    page.shown(app, 0, 20)
    assert page.holds(now) and now[0]["count"] == 3 and page.rows[0] == now[0]


def test_a_list_as_it_was_is_heard_as_nothing_moved(app):
    page = Page(opened(app, list="folder", account=w.ADA, folder="INBOX", first=0, count=20))
    assert heard(app, page.view) == {"ok": True, "batch": None}


def test_a_view_that_never_showed_a_window_shows_the_list_as_it_is_once_heard(app, world):
    view = opened(app, list="folder", account=w.ADA, folder="INBOX")
    apart(world, "late", 3)
    assert heard(app, view)["batch"] is None
    assert window(app, view, 0, 20)["total"] == listed(app, w.ADA, "INBOX")["total"] == view["total"] + 3


def test_a_tab_hears_its_rows_and_every_tabs_count_change(app, world):
    whole = listed(app, w.ADA, "INBOX")["items"]
    inbox = {"list": "folder", "account": w.ADA, "folder": "INBOX"}
    view = opened(app, **inbox, only="unread", first=0, count=50)
    page = Page(view)
    read = next(r for r in whole if r["unread"])
    assert app.post("/api/seen", {**{k: read[k] for k in ("key", "folder", "uid")}, "seen": True}).status == 200
    said = page.hears(app)
    assert said["counts"] == {**view["counts"], "unread": view["counts"]["unread"] - 1}
    assert read["key"] not in [r["key"] for r in page.rows.values()]
    assert page.total == view["total"] - 1
    assert "counts" not in heard(app, opened(app, **inbox))        # no tab, nothing counted


def test_a_tab_hears_the_copy_open_in_the_reader_stay_where_it_stands(app, world):
    whole = listed(app, w.ADA, "INBOX")["items"]
    read = next(r for r in whole if r["unread"])
    keep = {k: read[k] for k in ("key", "folder", "uid")}
    page = Page(opened(app, list="folder", account=w.ADA, folder="INBOX", only="unread", keep=keep, first=0, count=50))
    at = next(i for i, r in page.rows.items() if r["key"] == read["key"])
    assert app.post("/api/seen", {**keep, "seen": True}).status == 200
    batch = page.hears(app, keep)["batch"]
    assert [(r["first"], len(r["rows"])) for r in batch["ranges"]] == [(at, 1)]
    assert page.rows[at]["key"] == read["key"] and not page.rows[at]["unread"]


def copy(row):
    """A row's copy, as the page names the one open in the reader."""
    return {k: row[k] for k in ("key", "folder", "uid")}


def test_a_tab_hears_a_change_holding_the_copy_open_in_the_reader_now_not_the_one_open_as_it_opened(app, world):
    whole = listed(app, w.ADA, "INBOX")["items"]
    first, then = [r for r in whole if r["unread"]][:2]
    page = Page(opened(app, list="folder", account=w.ADA, folder="INBOX", only="unread", keep=copy(first), first=0, count=50))
    # The reader moves on from `first` to `then`, without the list opening again, and `then` is read.
    assert app.post("/api/seen", {**copy(first), "seen": True}).status == 200
    assert app.post("/api/seen", {**copy(then), "seen": True}).status == 200
    page.hears(app, copy(then))
    keys = [r["key"] for r in page.rows.values()]
    assert then["key"] in keys and first["key"] not in keys
    # Then the reader is closed: the copy it held is let go as the tab hears the next change.
    page.hears(app)
    assert then["key"] not in [r["key"] for r in page.rows.values()]


def test_a_view_let_go_is_not_found_when_asked_to_hear_a_change(app):
    view = opened(app, list="folder", account=w.ADA, folder="INBOX")
    assert app.post("/api/view/close", {"view": view["view"]}).status == 200
    assert app.post("/api/view/changed", {"view": view["view"]}).status == 404


@pytest.mark.parametrize("body", [{}, {"view": "one"}, {"view": -1}])
def test_a_change_that_names_no_view_is_a_bad_request(app, body):
    assert app.post("/api/view/changed", body).status == 400


def test_a_view_says_how_its_folders_sync_went_as_its_route_does(app):
    route = listed(app, w.ADA, "INBOX")
    view = opened(app, list="folder", account=w.ADA, folder="INBOX")
    for flag in ("syncing", "sync_failed", "catching_up"):
        assert view.get(flag) == route.get(flag)


def naming(folder):
    """A fault's `when`: an IMAP command whose arguments name `folder`."""
    return lambda args: any(folder in a for a in args)


def test_a_view_of_a_folder_whose_first_scan_failed_says_so(app, world):
    world.server.fail("EXAMINE", user=w.ADA, when=naming("Junk"))
    view = opened(app, list="folder", account=w.ADA, folder="Junk")
    assert view.get("sync_failed") is True and "syncing" not in view and "catching_up" not in view


def test_a_view_of_a_folder_still_on_its_first_scan_says_its_syncing(app, world):
    world.server.hold("EXAMINE", user=w.ADA, when=naming("Junk"))
    try:
        view = opened(app, list="folder", account=w.ADA, folder="Junk")     # after the first scan's wait
        assert view.get("syncing") is True and "sync_failed" not in view
    finally:
        world.server.let_go()
        app.settle()


def test_a_view_of_a_folder_read_before_says_its_catching_up_while_the_catch_up_runs(app, world):
    world.server.hold("EXAMINE", user=w.ADA, when=naming("Archive"))
    try:
        view = opened(app, list="folder", account=w.ADA, folder="Archive")  # a folder no open has caught up this run
        assert view.get("catching_up") is True and "syncing" not in view
    finally:
        world.server.let_go()
        app.settle()


def test_a_view_let_go_is_not_found(app):
    view = opened(app, list="folder", account=w.ADA, folder="INBOX")["view"]
    assert app.post("/api/view/close", {"view": view}).json == {"ok": True}
    assert app.post("/api/view/visible", {"view": view, "first": 0, "count": 10}).status == 404
    assert app.post("/api/view/close", {"view": view}).status == 404


def test_a_view_from_before_the_server_started_again_is_not_found_once_this_runs_views_open(app):
    before = opened(app, list="folder", account=w.ADA, folder="INBOX")["view"]
    app.restart()
    now = [opened(app, list="folder", account=w.ADA, folder="Archive")["view"] for _ in range(3)]
    assert before not in now
    assert app.post("/api/view/visible", {"view": before, "first": 0, "count": 10}).status == 404


def test_an_app_holds_the_last_16_views_and_lets_the_oldest_go(app):
    views = [opened(app, list="folder", account=w.ADA, folder="INBOX")["view"] for _ in range(17)]
    assert len(set(views)) == 17
    assert app.post("/api/view/visible", {"view": views[0], "first": 0, "count": 10}).status == 404
    assert app.post("/api/view/visible", {"view": views[1], "first": 0, "count": 10}).status == 200


@pytest.mark.parametrize("body", [
    {"list": "folder", "account": w.ADA, "folder": "__snoozed__"},     # read whole, not a window at a time
    {"list": "folder", "account": w.ADA, "folder": "INBOX", "first": 0, "count": 501},
])
def test_a_view_that_cant_be_held_is_refused(app, body):
    r = app.post("/api/view/open", body)
    assert (r.status, r.json["type"]) == (400, "/problems/refused")


@pytest.mark.parametrize("body", [
    {},
    {"list": "thread"},
    {"list": "folder", "folder": "INBOX"},
    {"list": "folder", "account": w.ADA},
    {"list": "inboxes", "first": 0},
    {"list": "inboxes", "first": -1, "count": 10},
    {"list": "inboxes", "grouped": "yes"},
])
def test_a_body_that_names_no_list_it_can_hold_is_a_bad_request(app, body):
    assert app.post("/api/view/open", body).status == 400


@pytest.mark.parametrize("body", [{}, {"view": "one", "first": 0, "count": 10}, {"view": 1}, {"view": -1, "first": 0, "count": 1}])
def test_a_window_that_names_no_view_or_rows_is_a_bad_request(app, body):
    assert app.post("/api/view/visible", body).status == 400


CONFIRM = "ada-inbox-02-lunch-confirm.eml"
INVITE = "ada-inbox-06-outlook-invite.eml"


def needing(app, world):
    """CONFIRM needs you by the step its verdict wrote, INVITE by its importance."""
    with app.stopped():
        c = store.conn()
        try:
            for name, importance, action in ((CONFIRM, 1, "Confirm the table for four"), (INVITE, 5, "")):
                c.execute("INSERT OR REPLACE INTO assessments(message_key, summary, importance, category, action, model, "
                          "created_at) VALUES(?,?,?,?,?,'stub','2026-11-02T11:00:00+00:00')",
                          (world.key(name), "A summary.", importance, "info", action))
            c.commit()
        finally:
            c.close()


def everything(app, **body):
    """Every row a view holds, in its order."""
    view = opened(app, **body, first=0, count=500)
    return [rows_of(view["batch"])[i] for i in range(view["total"])] if view["total"] else []


@pytest.mark.parametrize("grouped", [False, True])
def test_a_tab_holds_only_the_rows_it_shows_in_the_lists_order_and_counts_every_tab(app, world, grouped):
    needing(app, world)
    whole = listed(app, w.ADA, "INBOX", grouped)["items"]
    inbox = {"list": "folder", "account": w.ADA, "folder": "INBOX", "grouped": grouped}
    counts = {"everything": len(whole), "needs_you": sum(r["needs_you"] for r in whole),
              "unread": sum(r["unread"] for r in whole)}
    assert counts["needs_you"] >= 2 and 0 < counts["unread"] < len(whole)
    for only, shows in (("needs_you", lambda r: r["needs_you"]), ("unread", lambda r: r["unread"]),
                        ("everything", lambda r: True)):
        view = opened(app, **inbox, only=only)
        assert view["counts"] == counts, only
        assert view["total"] == len([r for r in whole if shows(r)]), only
        assert everything(app, **inbox, only=only) == [r for r in whole if shows(r)], only
    assert "counts" not in opened(app, **inbox)                  # no tab, nothing counted


def test_every_accounts_inbox_holds_a_tab_too(app, world):
    whole = inboxes(app)["items"]
    assert everything(app, list="inboxes", only="unread") == [r for r in whole if r["unread"]]
    assert {r["account"] for r in whole if r["unread"]} >= {w.ADA, w.BEA}


@pytest.mark.parametrize("grouped", [False, True])
def test_the_copy_open_in_the_reader_keeps_its_place_in_a_tab_it_no_longer_fits(app, world, grouped):
    whole = listed(app, w.ADA, "INBOX", grouped)["items"]
    read = next(r for r in whole if not r["unread"])
    keep = {k: read[k] for k in ("key", "folder", "uid")}
    inbox = {"list": "folder", "account": w.ADA, "folder": "INBOX", "grouped": grouped}
    assert everything(app, **inbox, only="unread", keep=keep) == [r for r in whole if r["unread"] or r == read]
    view = opened(app, **inbox, only="unread", keep=keep)
    assert view["counts"]["unread"] == view["total"] - 1         # counted as the tab counts it, the kept copy left out


def test_a_copy_kept_in_the_reader_and_already_in_its_tab_is_held_once(app):
    whole = listed(app, w.ADA, "INBOX")["items"]
    unread = next(r for r in whole if r["unread"])
    shown = everything(app, list="folder", account=w.ADA, folder="INBOX", only="unread",
                       keep={k: unread[k] for k in ("key", "folder", "uid")})
    assert shown == [r for r in whole if r["unread"]]


@pytest.mark.parametrize("body", [
    {"list": "inboxes", "only": "starred"},
    {"list": "inboxes", "keep": {"key": 1, "folder": "INBOX"}},
    {"list": "inboxes", "only": "unread", "keep": {"key": 1, "folder": "INBOX"}},
    {"list": "inboxes", "only": "unread", "keep": "INBOX"},
])
def test_a_tab_it_doesnt_know_or_a_kept_copy_it_cant_place_is_a_bad_request(app, body):
    assert app.post("/api/view/open", body).status == 400

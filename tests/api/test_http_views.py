"""The page's lists held as the core's views, over HTTP (`/api/view/open`, `/api/view/visible`, `/api/view/close`): a
folder of one account or every account's Inbox, its rows those its route lists, in the order they had as it opened (mail
that lands while it is held moves none, and a window holding a row the list no longer has is not found); the rows shown
and a page of 50 on each side held, and only those the page lacks sent; how its folder's sync went as it opened; a view let go,
past the 16 an App holds or from before the server started again, not found; and a window that asks too much, a view
that isn't a folder or a body that names no list, refused."""
from urllib.parse import quote

import pytest

from fixtures import world as w
import stored as store


def listed(app, account, folder, grouped=False):
    group = "&group=thread" if grouped else ""
    return app.get(f"/api/messages?account={account}&folder={quote(folder)}&limit=500{group}").json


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
    route = app.get("/api/inboxes?limit=500").json
    view = opened(app, list="inboxes", first=0, count=20)
    assert {r["account"] for r in route["items"]} >= {w.ADA, w.BEA}
    assert [rows_of(view["batch"])[i] for i in range(route["total"])] == route["items"]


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
    before = app.get("/api/inboxes?limit=500").json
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
    assert now["items"][0]["thread_id"] == at["thread_id"] and now["total"] == before["total"]  # its route lists it first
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
              "unread": sum(not r["seen"] for r in whole)}
    assert counts["needs_you"] >= 2 and 0 < counts["unread"] < len(whole)
    for only, shows in (("needs_you", lambda r: r["needs_you"]), ("unread", lambda r: not r["seen"]),
                        ("everything", lambda r: True)):
        view = opened(app, **inbox, only=only)
        assert view["counts"] == counts, only
        assert view["total"] == len([r for r in whole if shows(r)]), only
        assert everything(app, **inbox, only=only) == [r for r in whole if shows(r)], only
    assert "counts" not in opened(app, **inbox)                  # no tab, nothing counted


def test_every_accounts_inbox_holds_a_tab_too(app, world):
    whole = app.get("/api/inboxes?limit=500").json["items"]
    assert everything(app, list="inboxes", only="unread") == [r for r in whole if not r["seen"]]
    assert {r["account"] for r in whole if not r["seen"]} >= {w.ADA, w.BEA}


@pytest.mark.parametrize("grouped", [False, True])
def test_the_copy_open_in_the_reader_keeps_its_place_in_a_tab_it_no_longer_fits(app, world, grouped):
    whole = listed(app, w.ADA, "INBOX", grouped)["items"]
    read = next(r for r in whole if r["seen"])
    keep = {k: read[k] for k in ("key", "folder", "uid")}
    inbox = {"list": "folder", "account": w.ADA, "folder": "INBOX", "grouped": grouped}
    assert everything(app, **inbox, only="unread", keep=keep) == [r for r in whole if not r["seen"] or r == read]
    view = opened(app, **inbox, only="unread", keep=keep)
    assert view["counts"]["unread"] == view["total"] - 1         # counted as the tab counts it, the kept copy left out


def test_a_copy_kept_in_the_reader_and_already_in_its_tab_is_held_once(app):
    whole = listed(app, w.ADA, "INBOX")["items"]
    unread = next(r for r in whole if not r["seen"])
    shown = everything(app, list="folder", account=w.ADA, folder="INBOX", only="unread",
                       keep={k: unread[k] for k in ("key", "folder", "uid")})
    assert shown == [r for r in whole if not r["seen"]]


@pytest.mark.parametrize("body", [
    {"list": "inboxes", "only": "starred"},
    {"list": "inboxes", "keep": {"key": 1, "folder": "INBOX"}},
    {"list": "inboxes", "only": "unread", "keep": {"key": 1, "folder": "INBOX"}},
    {"list": "inboxes", "only": "unread", "keep": "INBOX"},
])
def test_a_tab_it_doesnt_know_or_a_kept_copy_it_cant_place_is_a_bad_request(app, body):
    assert app.post("/api/view/open", body).status == 400

"""The page's lists held as the core's views, over HTTP (`/api/view/open`, `/api/view/visible`, `/api/view/close`): a
folder of one account or every account's Inbox, its rows those its route lists, in its order; the rows shown and a page
of 50 on each side held, and only those the page lacks sent; how its folder's sync went as it opened; a view let go,
past the 16 an App holds or from before the server started again, not found; and a window that asks too much, a view
that isn't a folder or a body that names no list, refused."""
from urllib.parse import quote

import pytest

from fixtures import world as w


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

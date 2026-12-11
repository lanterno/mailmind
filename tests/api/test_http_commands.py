"""The contract's commands as the page sends them (/api/command/*, #90): rows filed and moved, a mark set and taken off, and
mail snoozed and woken. Each runs through the use case its route of old ran (the Mailbox's filing, and so its one path for a
change to mail on a server, and Attention's snooze), so each test says what changed on the server or in the lists, and what
a command that names nothing, or too much, is answered."""
from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
SCAM = "ada-inbox-12-scam.eml"
NEWSLETTER = "ada-inbox-03-newsletter.eml"
CI = "ada-inbox-04-ci.eml"
LUNCH = ("ada-inbox-01-lunch.eml", "ada-inbox-02-lunch-confirm.eml")
CY_THREAD = ("cy-inbox-01-thread-start.eml", "cy-inbox-02-thread-end.eml")
BEA = "bea-inbox-01-client.eml"


def boxes(world, name):
    return {box for _, box, *_ in world.where(name)["server"]}


def landed(app):
    app.work("commands")
    app.settle()


def inbox(app, account=w.ADA):
    return {m["key"] for m in app.get(f"/api/messages?account={account}&folder=INBOX&limit=200").json["items"]}


def test_a_row_filed_leaves_its_list_at_once_lands_on_the_server_and_comes_back_with_undo(app, world):
    r = app.post("/api/command/file", {"verb": "archive", "rows": [world.copy(RECEIPT)]})
    assert r.status == 200, r.json
    assert (r.json["ok"], r.json["count"], r.json["failed"], r.json["rows_failed"], r.json["partial"]) == (True, 1, 0, 0, False)
    assert r.json["undoable"] and r.json["filed"] == [world.copy(RECEIPT)]
    assert world.key(RECEIPT) not in inbox(app)
    landed(app)
    assert boxes(world, RECEIPT) == {"Archive"}
    assert app.post("/api/undo", {}).json["ok"]
    app.settle()
    assert boxes(world, RECEIPT) == {"INBOX"}


def test_a_row_that_stands_for_its_conversation_files_all_of_it_and_junk_takes_only_its_own_message(app, world):
    r = app.post("/api/command/file", {"verb": "trash", "rows": [{**world.copy(CY_THREAD[1]), "whole": True}]})
    assert (r.status, r.json["count"]) == (200, 2), r.json
    landed(app)
    assert all("INBOX" not in boxes(world, name) for name in CY_THREAD)
    r = app.post("/api/command/file", {"verb": "junk", "rows": [{**world.copy(LUNCH[1]), "whole": True}]})
    assert (r.status, r.json["count"]) == (200, 1), r.json
    landed(app)
    assert "INBOX" not in boxes(world, LUNCH[1]) and boxes(world, LUNCH[0]) == {"INBOX"}


def test_marked_rows_are_filed_as_one_and_one_undo_brings_them_all_back(app, world):
    rows = [world.copy(name) for name in (RECEIPT, SCAM, NEWSLETTER)]
    r = app.post("/api/command/file", {"verb": "archive", "rows": rows, "undo_group": "ug-marked"})
    assert (r.status, r.json["count"]) == (200, 3), r.json
    landed(app)
    assert all(boxes(world, name) == {"Archive"} for name in (RECEIPT, SCAM, NEWSLETTER))
    assert app.post("/api/undo", {"group": "ug-marked"}).json["ok"]
    app.settle()
    assert all(boxes(world, name) == {"INBOX"} for name in (RECEIPT, SCAM, NEWSLETTER))


def test_a_row_gone_is_not_found_and_too_many_rows_or_none_are_refused_whole(app, world):
    gone = {**world.copy(RECEIPT), "uid": 9999}
    r = app.post("/api/command/file", {"verb": "archive", "rows": [gone]})
    assert r.status == 404, r.json
    since = world.mark()
    for rows in ([], [world.copy(RECEIPT)] * 501):
        r = app.post("/api/command/file", {"verb": "archive", "rows": rows})
        assert r.status == 400, (len(rows), r.json)
    assert world.writes(since) == [] and world.key(RECEIPT) in inbox(app)


def test_rows_move_to_a_folder_picked_and_rows_of_two_accounts_are_refused_before_any_leaves(app, world):
    r = app.post("/api/command/move", {"to": "Archive", "rows": [world.copy(CI)]})
    assert (r.status, r.json["count"]) == (200, 1), r.json
    landed(app)
    assert boxes(world, CI) == {"Archive"}
    r = app.post("/api/command/move", {"to": "Archive", "rows": [world.copy(RECEIPT), world.copy(BEA)]})
    assert r.status == 400 and r.json["detail"] == "those are in different accounts", r.json
    assert world.key(RECEIPT) in inbox(app) and world.key(BEA) in inbox(app, w.BEA)


def test_a_mark_is_set_on_the_server_and_taken_off(app, world):
    r = app.post("/api/command/flag", {**world.copy(RECEIPT), "flag": "flagged", "on": True})
    assert (r.status, r.json["ok"]) == (200, True), r.json
    app.settle()
    assert any("\\Flagged" in flags for *_, flags in world.where(RECEIPT)["server"])
    assert app.post("/api/command/flag", {**world.copy(RECEIPT), "flag": "seen", "on": True}).status == 200
    assert app.post("/api/command/flag", {**world.copy(RECEIPT), "flag": "flagged", "on": False}).status == 200
    app.settle()
    [(_, _, _, flags)] = world.where(RECEIPT)["server"]
    assert "\\Seen" in flags and "\\Flagged" not in flags
    [row] = world.where(RECEIPT)["db"]
    assert (row["seen"], row["flagged"]) == (1, 0)


def test_a_mark_on_a_copy_gone_is_not_found_and_a_mark_it_may_not_set_is_refused(app, world):
    since = world.mark()
    assert app.post("/api/command/flag", {**world.copy(RECEIPT), "uid": 9999, "flag": "seen", "on": True}).status == 404
    for body in ({**world.copy(RECEIPT), "flag": "deleted", "on": True}, {**world.copy(RECEIPT), "flag": "seen"},
                 {"key": world.key(RECEIPT), "folder": "INBOX", "flag": "seen", "on": True}):
        assert app.post("/api/command/flag", body).status == 400, body
    app.settle()
    assert world.writes(since) == []


def test_copies_snoozed_leave_the_inbox_until_they_are_woken(app, world):
    r = app.post("/api/command/snooze", {"copies": [world.copy(RECEIPT), world.copy(SCAM)], "preset": "tomorrow"})
    assert (r.status, r.json["count"]) == (200, 2), r.json
    assert not {world.key(RECEIPT), world.key(SCAM)} & inbox(app)
    r = app.post("/api/command/unsnooze", {"copies": [world.copy(RECEIPT)]})
    assert (r.status, r.json) == (200, {"ok": True, "count": 1})
    assert world.key(RECEIPT) in inbox(app) and world.key(SCAM) not in inbox(app)


def test_a_conversation_snoozed_goes_before_the_copies_named_and_wakes_whole(app, world):
    [row] = [m for m in app.get(f"/api/messages?account={w.CY}&folder=INBOX&limit=200").json["items"]
             if m["key"] == world.key(CY_THREAD[1])]
    thread = {"account": w.CY, "thread_id": row["thread_id"]}
    r = app.post("/api/command/snooze", {**thread, "copies": [world.copy(RECEIPT)], "until": "2026-11-03T08:00:00"})
    assert (r.status, r.json["count"]) == (200, 3), r.json      # the reply in Sent among them
    assert world.key(RECEIPT) in inbox(app)
    assert not {world.key(name) for name in CY_THREAD} & inbox(app, w.CY)
    assert app.post("/api/command/unsnooze", thread).json["count"] == 3
    assert {world.key(name) for name in CY_THREAD} <= inbox(app, w.CY)


def test_a_snooze_that_names_nothing_or_no_time_is_refused(app, world):
    for body in ({"preset": "tomorrow"}, {"copies": [], "preset": "tomorrow"}, {"copies": [world.copy(RECEIPT)]},
                 {"copies": [world.copy(RECEIPT)], "preset": "someday"},
                 {"copies": [world.copy(RECEIPT)] * 501, "preset": "tomorrow"}):
        assert app.post("/api/command/snooze", body).status == 400, body
    assert app.post("/api/command/unsnooze", {}).status == 400
    assert world.key(RECEIPT) in inbox(app)

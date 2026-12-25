"""Mail changed over HTTP, by the core's commands (`mm_app::Command`, #90): rows filed, moved and marked, snoozed and
woken, their conversations muted, put aside to reply to later or waited on no more, what was done taken back, and a
change its server hasn't taken asked again or dropped.

A row is a message alone or the conversation it stands for, and one command takes rows of both, of any account. The
server names the group an Undo takes back. Each test says what changed on the mail server and in the lists, and the
last ones what a command is refused for."""
import json
from urllib.parse import quote

import pytest

import problems
import stored as store
from contract import keys, whole
from fixtures import world as w
from world_helpers import server_boxes

RECEIPT = "ada-inbox-05-receipt.eml"
SCAM = "ada-inbox-12-scam.eml"
CI = "ada-inbox-04-ci.eml"
LUNCH = ("ada-inbox-01-lunch.eml", "ada-inbox-02-lunch-confirm.eml")
CY_THREAD = ("cy-inbox-01-thread-start.eml", "cy-inbox-02-thread-end.eml")
BEA = "bea-inbox-01-client.eml"
# What a command answers of each thing it has nothing to say of.
NOTHING = {"count": 0, "failed": 0, "rows_failed": 0, "partial": False, "filed": [], "waiting_for_full_run": 0}


def done(answer, **said):
    """Holds the command to have been carried out and to say `said` and no more, beside the group an Undo names to take
    it back: answers that group, None where there is none."""
    assert answer.status == 200, answer.json
    group = answer.json.get("undo_group")
    assert answer.json == {**NOTHING, **said, **({"undo_group": group} if group else {})}
    return group


def boxes(world, *names):
    """The mailboxes these messages are in on their servers."""
    return {box for name in names for _, box in server_boxes(world, name)}


def flags(world, name):
    """The marks on the message in its Inbox, on its server."""
    [marks] = [marks for _, box, _, marks in world.where(name)["server"] if box == "INBOX"]
    return set(marks)


def gone(world, name):
    """A copy that isn't there."""
    return {**world.copy(name), "uid": 9999}


def answer_due(app, world, name, kind="received"):
    """`name`'s conversation waits on an answer from its person, or on theirs (`sent`), as the minute's round marks
    one."""
    row = world.row(name)
    with app.stopped(), store.write() as c:
        c.execute("INSERT INTO followups(account, thread_id, kind, state, first_sent_ts, last_msg_ts, due_ts, "
                  "created_at) VALUES(?,?,?,'due',1793500000,1793500000,1793600000,'2026-11-01T00:00:00+00:00')",
                  (row["account"], row["thread_id"], kind))


# -- filed and moved ---------------------------------------------------------------------------------------------------

def test_a_row_filed_leaves_its_list_at_once_lands_on_the_server_and_comes_back_with_undo(app, world):
    group = done(app.file("archive", world.copy(RECEIPT)), count=1, filed=[world.copy(RECEIPT)])
    assert world.key(RECEIPT) not in keys(app.folder(w.ADA))
    app.settle()
    assert boxes(world, RECEIPT) == {"Archive"}
    assert done(app.undo(group), count=1, undone="Archived") is None
    app.settle()
    assert boxes(world, RECEIPT) == {"INBOX"} and world.key(RECEIPT) in keys(app.folder(w.ADA))


def test_a_conversations_row_files_all_of_it_and_junk_takes_only_its_own_message(app, world):
    [row] = [r for r in app.folder(w.CY, grouped=True) if r["whole"]]
    assert app.file("trash", whole(row)).json["count"] == 2
    app.settle()
    assert "INBOX" not in boxes(world, *CY_THREAD)
    done(app.file("junk", world.whole(LUNCH[1])), count=1, filed=[world.copy(LUNCH[1])])
    app.settle()
    assert boxes(world, LUNCH[1]) == {"Junk"} and boxes(world, LUNCH[0]) == {"INBOX"}


def test_messages_and_conversations_of_every_account_are_filed_as_one_and_one_undo_brings_them_all_back(app, world):
    everything = (RECEIPT, *LUNCH, BEA, *CY_THREAD)
    r = app.file("archive", world.copy(RECEIPT), world.whole(LUNCH[1]), world.copy(BEA), world.whole(CY_THREAD[1]))
    assert (r.json["count"], r.json["rows_failed"]) == (6, 0)
    assert sorted(keys(r.json["filed"])) == sorted(world.key(name) for name in everything)
    app.settle()
    assert "INBOX" not in boxes(world, *everything)
    done(app.undo(r.json["undo_group"]), count=6, undone="Archived")
    app.settle()
    assert all("INBOX" in boxes(world, name) for name in everything)


def test_a_group_takes_back_its_own_command_and_leaves_what_was_filed_after_it(app, world):
    first = done(app.file("archive", world.copy(RECEIPT)), count=1, filed=[world.copy(RECEIPT)])
    done(app.file("archive", world.copy(CI)), count=1, filed=[world.copy(CI)])
    app.settle()
    done(app.undo(first), count=1, undone="Archived")
    assert (boxes(world, RECEIPT), boxes(world, CI)) == ({"INBOX"}, {"Archive"})
    assert app.undo(first).status == 404 and boxes(world, CI) == {"Archive"}
    done(app.undo(), count=1, undone="Archived")                    # with no group, the last thing done
    assert boxes(world, CI) == {"INBOX"}


def test_a_row_gone_is_counted_beside_those_filed_and_alone_is_not_found(app, world):
    done(app.file("archive", gone(world, CI), world.copy(RECEIPT)), count=1, rows_failed=1, filed=[world.copy(RECEIPT)])
    app.settle()
    since = world.mark()
    assert app.file("archive", gone(world, CI)).status == 404
    app.settle()
    assert world.writes(since) == [] and boxes(world, CI) == {"INBOX"}


def test_a_selection_of_any_size_is_one_command(app, world):
    """All of a large folder names its rows in more than the 1 MB another route's body may hold."""
    first, last = world.copy(RECEIPT), world.copy(CI)
    rows = [first] * 29_999 + [last]
    assert len(json.dumps(rows)) > 1 << 20
    done(app.file("archive", *rows), count=2, filed=[first, last])


def test_rows_move_to_a_folder_picked_and_rows_of_two_accounts_are_refused_before_any_leaves(app, world):
    assert app.move("Archive", world.copy(CI), world.whole(LUNCH[1])).json["count"] == 3
    app.settle()
    assert boxes(world, CI, *LUNCH) == {"Archive"}
    r = app.move("Archive", world.copy(RECEIPT), world.copy(BEA))
    assert (r.status, r.json) == (400, problems.refused("those are in different accounts"))
    assert world.key(RECEIPT) in keys(app.folder(w.ADA)) and world.key(BEA) in keys(app.folder(w.BEA))


# -- marked ------------------------------------------------------------------------------------------------------------

def test_a_mark_is_set_on_the_server_and_taken_off_and_is_nothing_to_undo(app, world):
    assert done(app.flag("flagged", world.copy(RECEIPT)), count=1) is None
    app.settle()
    assert flags(world, RECEIPT) == {"\\Flagged"}
    done(app.flag("seen", world.copy(RECEIPT)), count=1)
    done(app.flag("flagged", world.copy(RECEIPT), on=False), count=1)
    app.settle()
    assert flags(world, RECEIPT) == {"\\Seen"}
    row = app.row(w.ADA, "INBOX", key=world.key(RECEIPT)).json
    assert (row["unread"], row["flagged"]) == (False, False)
    assert app.undo().status == 404


def test_a_conversation_is_read_whole_and_reads_as_unread_or_starred_by_its_own_message_alone(app, world):
    start, end = CY_THREAD
    both = world.whole(end)
    assert app.flag("seen", both, world.copy(RECEIPT)).json["count"] == 2           # one of the two was read already
    app.settle()
    assert "\\Seen" in flags(world, start) & flags(world, end) & flags(world, RECEIPT)
    done(app.flag("seen", both, on=False), count=1)
    done(app.flag("flagged", both), count=1)
    app.settle()
    assert flags(world, end) == {"\\Flagged"} and flags(world, start) == {"\\Seen", "\\Answered"}
    done(app.flag("flagged", world.copy(start)), count=1)
    done(app.flag("flagged", both, on=False), count=2)                              # and unstarred whole
    app.settle()
    assert "\\Flagged" not in flags(world, start) | flags(world, end)


# -- snoozed -----------------------------------------------------------------------------------------------------------

def test_messages_snoozed_leave_the_inbox_until_they_are_woken(app, world):
    r = app.snooze(world.copy(RECEIPT), world.copy(SCAM), gone(world, CI), preset="tomorrow")
    done(r, count=2, rows_failed=1, until=r.json["until"])
    assert keys(app.rows("snoozed")) == [world.key(RECEIPT), world.key(SCAM)]
    assert not {world.key(RECEIPT), world.key(SCAM)} & set(keys(app.folder(w.ADA)))
    done(app.command("unsnooze", world.copy(RECEIPT)), count=1)
    assert keys(app.rows("snoozed")) == [world.key(SCAM)] and world.key(RECEIPT) in keys(app.folder(w.ADA))


def test_a_conversation_is_snoozed_whole_in_every_folder_and_wakes_whole(app, world):
    before = app.folder(w.CY)
    r = app.snooze(world.whole(CY_THREAD[1]), until="2026-11-03T08:00:00")
    done(r, count=3, until=1793692800)                                      # the reply in Sent among them
    assert not {world.key(name) for name in CY_THREAD} & set(keys(app.folder(w.CY)))
    [row] = app.rows("snoozed")                                             # one row, by the last they wrote
    assert (row["key"], row["count"], row["whole"]) == (world.key(CY_THREAD[-1]), 3, True)
    assert app.get(f"/api/folders?account={quote(w.CY)}").json["snoozed"] == 1
    assert app.folder(w.CY, "[Gmail]/Sent Mail") == []
    done(app.command("unsnooze", world.whole(CY_THREAD[1])), count=3)
    assert app.folder(w.CY) == before


def test_a_snooze_until_a_second_is_taken_back_by_its_group(app, world):
    group = done(app.snooze(world.copy(RECEIPT), until=1793700000), count=1, until=1793700000)
    done(app.undo(group), count=1, undone="Snoozed")
    assert app.rows("snoozed") == [] and world.key(RECEIPT) in keys(app.folder(w.ADA))


@pytest.mark.parametrize("until", ["someday", 1693700000])
def test_a_snooze_until_no_time_to_come_is_refused(app, world, until):
    r = app.snooze(world.copy(RECEIPT), until=until)
    assert (r.status, r.json) == (400, problems.refused("bad snooze time"))
    assert world.key(RECEIPT) in keys(app.folder(w.ADA))


# -- what a conversation is to a person --------------------------------------------------------------------------------

def test_conversations_are_muted_together_by_a_copy_or_by_their_row_and_speak_again(app, world):
    rows = (world.whole(LUNCH[1]), world.copy(RECEIPT))
    group = done(app.command("mute", *rows), count=2)
    muted = {world.key(LUNCH[1]), world.key(RECEIPT)}
    assert not {*muted, world.key(LUNCH[0])} & set(keys(app.folder(w.ADA))) and set(keys(app.rows("muted"))) == muted
    done(app.undo(group), count=2, undone="Muted")
    assert app.rows("muted") == [] and muted <= set(keys(app.folder(w.ADA)))
    done(app.command("mute", *rows), count=2)
    assert done(app.command("unmute", *rows), count=2) is None
    assert app.rows("muted") == [] and muted <= set(keys(app.folder(w.ADA)))


@pytest.mark.parametrize("named", ["whole", "copy"])
def test_a_conversation_goes_in_the_stack_to_reply_to_and_comes_off_it(app, world, named):
    row = getattr(world, named)(RECEIPT)
    assert done(app.command("reply_later", row, on=True), count=1) is None
    assert keys(app.rows("reply_later")) == [world.key(RECEIPT)]
    done(app.command("reply_later", row, on=False), count=1)
    assert app.rows("reply_later") == []


@pytest.mark.parametrize("named", ["whole", "copy"])
def test_an_answer_waited_on_is_waited_on_no_more(app, world, named):
    answer_due(app, world, BEA)
    assert keys(app.rows("waiting")) == [world.key(BEA)]
    assert done(app.command("dismiss_follow_up", getattr(world, named)(BEA)), count=1) is None
    assert app.rows("waiting") == []


def test_mail_that_arrives_in_a_muted_conversation_is_marked_read_once_and_not_again_where_its_server_refuses(app, world):
    """In a folder a person may only read, the mark is refused and the message is unread again. No later sync asks for it
    again, nor does one of a message the person marked unread."""
    lunch = world.row(LUNCH[1])
    done(app.command("mute", world.whole(LUNCH[1])), count=1)
    app.work("commands")

    def comes(n, refused):
        if refused:
            world.server.fail("UID STORE", "NO [CANNOT] read only", user=w.ADA, times=None)
        since = world.mark()
        uid = world.deliver(w.ADA, "INBOX", w.variant(LUNCH[1], Message_ID=f"<more-{n}@lin.example.test>",
                                                      In_Reply_To=lunch["message_id"]))
        for _ in range(3):
            app.work("commands")
            app.work("sync", w.ADA, "INBOX")
        world.server.clear_faults()
        [row] = store.q("SELECT message_key AS key, folder, uid, seen FROM messages WHERE account=? AND uid=? AND folder='INBOX'",
                        w.ADA, uid)
        return row.pop("seen"), sum("STORE" in line for line in world.writes(since)), row

    assert comes(1, refused=True)[:2] == (0, 1)
    seen, stores, copy = comes(2, refused=False)
    assert (seen, stores) == (1, 1)
    done(app.flag("seen", copy, on=False), count=1)
    for _ in range(2):
        app.work("commands")
        app.work("sync", w.ADA, "INBOX")
    assert store.q("SELECT seen FROM messages WHERE uid=? AND folder='INBOX' AND account=?", copy["uid"], w.ADA) == [{"seen": 0}]


def test_a_muted_conversation_is_waited_on_nowhere_and_is_again_once_the_mute_is_undone(app, world):
    """The lists, their counts and the brief's card leave it out from the mute on, and what a person put aside is there
    after an Undo however long it took: the rounds between took none of it away."""
    answer_due(app, world, CI, "sent")
    done(app.command("reply_later", world.whole(RECEIPT), on=True), count=1)

    def waited():
        others = app.get("/api/waiting-on-others").json["items"]
        counts = app.get(f"/api/folders?account={w.ADA}").json
        return (keys(app.rows("waiting")), counts["waiting"], keys(others),
                keys(app.rows("reply_later")), counts["replylater"])

    before = waited()
    assert before == ([world.key(CI)], 1, [world.key(CI)], [world.key(RECEIPT)], 1)
    muted = [done(app.command("mute", world.whole(name)), count=1) for name in (CI, RECEIPT)]
    assert waited() == ([], 0, [], [], 0)
    app.work("follow-ups")
    assert waited() == ([], 0, [], [], 0)
    for group in reversed(muted):
        assert app.undo(group).status == 200
    assert waited() == before


# -- taken back --------------------------------------------------------------------------------------------------------

def test_an_undo_passes_over_what_cant_be_taken_back_and_with_nothing_left_says_so(app, world):
    group = done(app.command("mute", world.copy(LUNCH[1])), count=1)
    done(app.command("reply_later", world.copy(RECEIPT), on=True), count=1)
    done(app.undo(), count=1, undone="Muted")
    assert keys(app.rows("reply_later")) == [world.key(RECEIPT)]
    for named in (group, None):
        r = app.undo(named)
        assert (r.status, r.json) == (404, problems.not_found(empty=True)), named


def test_an_undo_its_server_stopped_says_so_and_can_be_asked_again(app, world):
    done(app.file("archive", world.copy(RECEIPT)), count=1, filed=[world.copy(RECEIPT)])
    app.settle()
    world.server.fail("SELECT", user=w.ADA, times=None)
    world.server.fail("LOGIN", user=w.ADA, times=None)
    world.server.end_connections(w.ADA)
    r = app.undo()
    assert (r.status, r.json) == (502, problems.unreachable(
        "Couldn’t undo: the mail server couldn’t be reached. Try again in a moment."))
    world.server.clear_faults()
    done(app.undo(), count=1, undone="Archived")
    assert boxes(world, RECEIPT) == {"INBOX"}


# -- a change its server hasn't taken ----------------------------------------------------------------------------------

def test_a_change_its_server_hasnt_taken_is_asked_again_and_then_dropped(app, world):
    for command in ("UID MOVE", "UID COPY"):
        world.server.fail(command, user=w.ADA, times=None)
    for name in (RECEIPT, SCAM):
        assert app.file("archive", world.copy(name)).status == 200
        app.settle()
    stuck = app.get("/api/pending").json["items"]
    assert [(i["op"], i["state"]) for i in stuck] == [("archive", "error")] * 2, stuck
    retried, dropped = sorted(i["id"] for i in stuck)
    world.server.clear_faults()
    done(app.command("retry_change", id=retried), count=1)
    app.work("commands")
    app.settle()
    assert boxes(world, RECEIPT) == {"Archive"}
    done(app.command("discard_change", id=dropped), count=1)
    app.settle()
    assert boxes(world, SCAM) == {"INBOX"} and world.key(SCAM) in keys(app.folder(w.ADA))
    assert app.get("/api/pending").json["items"] == []
    for command in ("retry_change", "discard_change"):
        assert app.command(command, id=retried).status == 404


# -- refused -----------------------------------------------------------------------------------------------------------

@pytest.mark.parametrize("command", [
    {},
    {"command": "expunge"},
    {"command": "file"},
    {"command": "file", "verb": "delete"},
    {"command": "move"},
    {"command": "flag", "flag": "seen"},                                    # on or off: it must say
    {"command": "flag", "flag": "deleted", "on": True},
    {"command": "snooze"},
    {"command": "snooze", "when": {"preset": "someday"}},
    {"command": "snooze", "when": {"preset": "tomorrow", "until": 1793700000}},
    {"command": "snooze", "preset": "tomorrow"},
    {"command": "reply_later"},
    {"command": "mute", "undo_group": "mine"},                              # the server names the group
    {"command": "undo"},                                                    # it is about no rows
])
def test_a_command_it_doesnt_know_or_that_lacks_a_part_is_a_bad_request(app, world, command):
    since = world.mark()
    r = app.post("/api/command", {**command, "rows": [{"copy": world.copy(RECEIPT)}]})
    assert (r.status, r.json) == (400, problems.BAD_REQUEST)
    app.settle()
    assert world.writes(since) == [] and world.key(RECEIPT) in keys(app.folder(w.ADA))


@pytest.mark.parametrize("command", [
    {"command": "file", "verb": "archive"}, {"command": "move", "to": "Archive"},
    {"command": "flag", "flag": "seen", "on": True}, {"command": "opened"},
    {"command": "snooze", "when": {"preset": "tomorrow"}},
    {"command": "unsnooze"}, {"command": "mute"}, {"command": "unmute"}, {"command": "reply_later", "on": True},
    {"command": "dismiss_follow_up"},
], ids=lambda command: command["command"])
def test_a_command_about_no_rows_or_a_row_named_in_part_is_a_bad_request(app, world, command):
    copy = world.copy(RECEIPT)
    no_uid = {"key": copy["key"], "folder": copy["folder"]}
    conversation = world.whole(RECEIPT)["conversation"]
    in_part = (copy, {"copy": no_uid}, {"copy": copy, "whole": True}, {"conversation": conversation},
               {"copy": copy, "conversation": {"account": w.ADA}})
    for named in ({}, {"rows": []}, *({"rows": [row]} for row in in_part)):
        r = app.post("/api/command", {**command, **named})
        assert (r.status, r.json) == (400, problems.BAD_REQUEST), named


def test_read_only_no_command_reaches_a_server_and_what_is_kept_here_alone_goes_on(app, world):
    assert app.snooze(world.copy(SCAM), preset="tomorrow").status == 200
    assert app.command("mute", world.copy(CI)).status == 200
    done(app.file("archive", world.copy(RECEIPT)), count=1, filed=[world.copy(RECEIPT)])
    app.settle()
    app.env["MAILMIND_PROFILE"] = "read-only"
    answer_due(app, world, BEA)                                                     # and the server starts read-only
    since, row = world.mark(), world.whole(LUNCH[1])
    for refused in (app.file("archive", row), app.move("Archive", row), app.flag("seen", row),
                    app.command("opened", row), app.command("mute", row), app.snooze(row, preset="tomorrow"),
                    app.undo(), app.command("retry_change", id=1)):
        assert (refused.status, refused.json) == (409, problems.read_only())
    for command, name, listed in (("unsnooze", SCAM, "snoozed"), ("unmute", CI, "muted"),
                                  ("dismiss_follow_up", BEA, "waiting")):
        assert keys(app.rows(listed)) == [world.key(name)], listed
        done(app.command(command, world.copy(name)), count=1)
        assert app.rows(listed) == [], listed
    done(app.command("reply_later", row, on=True), count=1)
    assert keys(app.rows("reply_later")) == [world.key(LUNCH[1])]
    app.settle()
    assert world.writes(since) == []

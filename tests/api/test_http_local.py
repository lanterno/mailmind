"""The actions that never touch the server: snooze and its presets, mute, follow-ups and Reply
Later, with the views that list them and the timers that wake them. The clock is frozen at
conftest.NOW (Monday 2026-11-02 12:00 UTC) and moved on where a test needs time to pass. The
golden files are in tests/golden/http_local/.
"""
from datetime import datetime, timedelta, timezone

import pytest

from contract import NOWHERE
from fixtures import world as w
from server_constants import EXPIRE_DAYS
from stored import rows

RECEIPT = "ada-inbox-05-receipt.eml"


def conversation(**named):
    """A conversation by its account and thread, with no message of it that is there."""
    return {"copy": NOWHERE, "conversation": named}


@pytest.fixture
def said(golden):
    """`said(label, answer)`: a command's answer, on the record."""
    def record(label, answer):
        if "undo_group" in answer.json:                    # the server draws its name
            golden.alias(answer.json["undo_group"], "<undo group>")
        golden.record(label, answer)
    return record


@pytest.fixture
def listing(golden):
    """`listing(label, rows)`: a list's rows on the record as (subject, unread), the part these tests change."""
    return lambda label, listed: golden.note(label, [[row["subject"], row["unread"]] for row in listed])


# ── snooze ───────────────────────────────────────────────────────────────

@pytest.mark.parametrize("preset", ["later_today", "tomorrow", "weekend", "next_week"])
def test_snooze_presets_from_monday_noon(app, world, preset):
    r = app.snooze(world.copy(RECEIPT), preset=preset)
    wake = datetime.fromtimestamp(r.json["until"], timezone.utc)
    assert r.json["count"] == 1
    assert wake == {"later_today": datetime(2026, 11, 2, 15, 0, tzinfo=timezone.utc),
                    "tomorrow": datetime(2026, 11, 3, 8, 0, tzinfo=timezone.utc),
                    "weekend": datetime(2026, 11, 7, 8, 0, tzinfo=timezone.utc),
                    "next_week": datetime(2026, 11, 9, 8, 0, tzinfo=timezone.utc)}[preset]


def test_later_today_after_nine_at_night_means_tomorrow_morning(app, world):
    app.clock.move_to(datetime(2026, 11, 2, 22, 30, tzinfo=timezone.utc))
    r = app.snooze(world.copy(RECEIPT), preset="later_today")
    assert r.json["count"] == 1
    assert datetime.fromtimestamp(r.json["until"], timezone.utc) == datetime(2026, 11, 3, 8, 0, tzinfo=timezone.utc)


def test_snooze_list_wake_and_undo(app, golden, world, said, listing):
    receipt = world.pk(RECEIPT)
    until = int(datetime(2026, 11, 2, 18, 0, tzinfo=timezone.utc).timestamp())
    said("snooze one until 18:00", app.snooze(world.copy(RECEIPT), until=until))
    said("snooze one until an ISO time",
         app.snooze(world.copy("ada-inbox-09-rfc2047-folded.eml"), until="2026-11-03T09:30:00+00:00"))
    listing("Ada's INBOX while both sleep", app.folder(w.ADA))
    listing("Ada's Snoozed", app.rows("snoozed", account=w.ADA))
    said("undo the ISO snooze", app.undo())
    listing("Ada's Snoozed after undo", app.rows("snoozed", account=w.ADA))

    app.clock.move_to(datetime(2026, 11, 2, 18, 0, 1, tzinfo=timezone.utc))
    app.work("snoozes")
    golden.note("after 18:00 the receipt wakes unread", rows(
        """SELECT m.subject, m.seen, z.until AS snoozed_until FROM messages m
           LEFT JOIN snoozes z ON z.message_key=m.message_key AND z.folder=m.folder WHERE m.pk=?""", receipt))
    listing("Ada's Snoozed after the wake", app.rows("snoozed", account=w.ADA))


def test_snooze_refusals_and_targets(app, golden, world, said):
    receipt, lunch = world.copy(RECEIPT), world.whole("ada-inbox-01-lunch.eml")
    past = int(datetime(2026, 11, 1, tzinfo=timezone.utc).timestamp())
    said("snooze: an unknown preset", app.snooze(receipt, preset="someday"))
    said("snooze: a time in the past", app.snooze(receipt, until=past))
    said("snooze: a time over a year away", app.snooze(receipt, until="2027-12-01T00:00:00+00:00"))
    said("snooze: a time that isn't one", app.snooze(receipt, until="soon"))
    said("snooze: no time at all", app.snooze(receipt))
    said("snooze: no target", app.snooze(preset="tomorrow"))
    said("snooze: a missing message", app.snooze(NOWHERE, preset="tomorrow"))
    said("snooze: a whole thread", app.snooze(lunch, preset="tomorrow"))
    said("snooze: two messages and one that is missing", app.snooze(
        world.copy("bea-inbox-01-client.eml"), NOWHERE, world.copy("cy-inbox-03-unrelated.eml"), preset="tomorrow"))
    said("snooze: a key that isn't a number", app.snooze({**receipt, "key": "x"}, preset="tomorrow"))
    golden.note("snoozed rows", rows("""SELECT m.account, m.subject, z.until AS snoozed_until FROM snoozes z
                                        JOIN messages m ON m.message_key=z.message_key AND m.folder=z.folder ORDER BY m.pk"""))
    said("unsnooze the lunch thread", app.command("unsnooze", lunch))
    said("unsnooze nothing", app.command("unsnooze"))
    golden.note("snoozed rows after", rows("""SELECT m.account, m.subject FROM snoozes z
                                              JOIN messages m ON m.message_key=z.message_key AND m.folder=z.folder ORDER BY m.pk"""))


# ── mute ─────────────────────────────────────────────────────────────────

def test_mute_hides_a_thread_marks_it_read_and_undo_restores_it(app, golden, world, said, listing):
    lunch = "ada-inbox-02-lunch-confirm.eml"
    thread = world.row(lunch)["thread_id"]
    its_rows = "SELECT folder, subject, seen FROM messages WHERE thread_id=? ORDER BY pk"
    said("mute the lunch thread by key", app.command("mute", world.copy(lunch)))
    golden.note("the thread's rows", rows(its_rows, thread))
    said("mute it again", app.command("mute", conversation(account=w.ADA, thread_id=thread)))
    listing("Ada's INBOX", app.folder(w.ADA))
    listing("Ada's Muted", app.rows("muted", account=w.ADA))
    said("undo the mute", app.undo())
    golden.note("the thread's rows after undo", rows(its_rows, thread))
    golden.note("muted", rows("SELECT * FROM muted"))
    said("mute, then unmute", app.command("mute", world.copy(lunch)))
    said("unmute", app.command("unmute", world.copy(lunch)))
    golden.note("muted after unmute", rows("SELECT * FROM muted"))
    said("mute: an account that isn't configured",
         app.command("mute", conversation(account="zed@example.test", thread_id="t")))
    said("mute: no thread", app.command("mute", conversation(account=w.ADA)))
    said("mute: a missing message", app.command("mute", NOWHERE))
    said("mute: nothing", app.command("mute"))


# ── follow-ups and Reply Later ─────────────────────────────────────────────

def test_waiting_follow_ups_and_dismissal(app, golden, world, ai, said, listing):
    # A received thread waits on you only once AI has called it important or action-needed; the
    # fake API calls every message action-needed.
    app.work("assess")
    golden.note("messages summarized", rows("SELECT count(*) AS n FROM assessments")[0]["n"])
    app.work("follow-ups")
    golden.note("follow-ups at Monday noon", rows(
        "SELECT account, thread_id, kind, state, due_ts FROM followups ORDER BY account, thread_id"))
    app.clock.shift(timedelta(days=4))
    app.work("follow-ups")
    golden.note("follow-ups four days later", rows(
        "SELECT account, thread_id, kind, state, due_ts FROM followups ORDER BY account, thread_id"))
    for acct in (w.ADA, w.BEA, w.CY):
        listing(f"{acct}'s Waiting", app.rows("waiting", account=acct))
    due = rows("SELECT account, thread_id FROM followups WHERE state='due' ORDER BY account, thread_id")
    said("dismiss the first", app.command("dismiss_follow_up", conversation(**due[0])))
    said("dismiss nothing", app.command("dismiss_follow_up"))
    golden.note("follow-ups after dismissal", rows(
        "SELECT account, thread_id, kind, state FROM followups ORDER BY account, thread_id"))


def test_reply_later_pins_and_unpins(app, golden, world, said, listing):
    client = "bea-inbox-01-client.eml"
    said("reply later to Ivo", app.command("reply_later", world.copy(client), on=True))
    golden.note("follow-ups", rows("SELECT account, thread_id, kind, state FROM followups"))
    listing("Bea's Reply Later", app.rows("reply_later", account=w.BEA))
    said("un-pin it", app.command("reply_later", world.whole(client), on=False))
    listing("Bea's Reply Later after", app.rows("reply_later", account=w.BEA))
    said("reply later to nothing", app.command("reply_later", on=True))


def test_reply_later_records_when_the_thread_last_moved(app, world):
    client = world.row("bea-inbox-01-client.eml")           # its thread also holds a later draft of Bea's
    app.command("reply_later", world.copy("bea-inbox-01-client.eml"), on=True)
    [row] = rows("SELECT last_msg_ts FROM followups")
    assert row["last_msg_ts"] == client["ts"]


def test_a_conversation_done_with_in_reply_later_isnt_waited_on_until_more_comes_in_it(app, world, ai):
    app.work("assess")
    name = "bea-inbox-02-security.eml"                      # the next test's: waited on once it is four days old
    alert = world.row(name)
    app.command("reply_later", world.copy(name), on=True)
    app.clock.shift(timedelta(days=4))
    app.command("reply_later", world.copy(name), on=False)
    app.work("follow-ups")
    assert app.rows("waiting", account=w.BEA) == app.rows("reply_later", account=w.BEA) == []
    more = w.variant(name, Message_ID="<signin-again@bank.example.test>", Date="Mon, 02 Nov 2026 13:00:00 +0000")
    world.deliver(w.BEA, "INBOX", f"In-Reply-To: {alert['message_id']}\r\n".encode() + more, flags=(r"\Seen",))
    app.work("follow-ups")
    assert [row["thread"] for row in app.rows("waiting", account=w.BEA)] == [alert["thread_id"]], "more came since"


def test_a_received_nudge_stops_after_the_expiry_window(app, world, ai):
    app.work("assess")
    alert = world.row("bea-inbox-02-security.eml")          # in Bea's Inbox, read, unanswered, 31 Oct
    app.clock.shift(timedelta(days=4))
    app.work("follow-ups")
    assert rows("SELECT state FROM followups WHERE thread_id=?", alert["thread_id"]) == [{"state": "due"}]
    app.clock.move_to(datetime.fromtimestamp(alert["ts"], timezone.utc)
                      + timedelta(days=EXPIRE_DAYS, hours=1))
    app.work("follow-ups")
    assert rows("SELECT state FROM followups WHERE thread_id=?", alert["thread_id"]) == []

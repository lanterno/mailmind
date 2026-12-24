"""The lists that aren't folders, held over HTTP as the core's views (`mm_app::MailList`, #90): what is snoozed,
muted, waited on or put aside to reply to, of one account or of every one; what a search finds; and the brief's, which
are what needs you, what is safe to file and a topic by its name.

Each holds the mail the test marked, or that the database says fits, as the contract's rows, whose fields the golden
files pin, and hears a change as a folder's view does (test_http_views.py). A search holds the message open in the
reader where it stood, though it no longer finds it, until the reader moves on."""
from datetime import timedelta

import pytest

import problems
import stored as store
from contract import HeldList, copy_of, keys, sent
from fakes import anthropic_api as fa
from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
LUNCH = "ada-inbox-01-lunch.eml"
CONFIRM = "ada-inbox-02-lunch-confirm.eml"
NEWSLETTER = "ada-inbox-03-newsletter.eml"
CI = "ada-inbox-04-ci.eml"
INVITE = "ada-inbox-06-outlook-invite.eml"
CLIENT = "bea-inbox-01-client.eml"


def named(world, *names):
    return [world.key(name) for name in names]


# -- snoozed, muted, waited on, put aside ------------------------------------------------------------------------------

@pytest.fixture
def marked(app, world):
    """Mail on each of the four lists, of both Ada's and Bea's."""
    with app.stopped(), store.write() as c:
        for name, kind, due in ((CI, "sent", 1793600000), (INVITE, "received", 1793700000),
                                (CLIENT, "sent", 1793650000)):
            row = store.get_message(c, world.pk(name))
            c.execute("INSERT INTO followups(account, thread_id, kind, state, first_sent_ts, last_msg_ts, due_ts, "
                      "created_at) VALUES(?,?,?,'due',1793500000,1793500000,?,'2026-11-01T00:00:00+00:00')",
                      (row["account"], row["thread_id"], kind, due))
    assert app.snooze(world.copy("bea-inbox-02-security.eml"), preset="next_week").status == 200
    assert app.snooze(world.copy(RECEIPT), preset="tomorrow").status == 200
    assert app.command("mute", world.copy(CONFIRM), world.copy("bea-clients-01-harbor.eml")).status == 200
    for name in ("cy-inbox-01-thread-start.eml", NEWSLETTER):
        assert app.command("reply_later", world.copy(name), on=True).status == 200
        app.clock.shift(timedelta(minutes=1))


LISTS = {
    "snoozed": (RECEIPT, "bea-inbox-02-security.eml"),                      # the first to wake first
    "muted": (CONFIRM, "bea-clients-01-harbor.eml"),                   # the newest first, by each conversation's latest
    "waiting": (INVITE, CLIENT, CI),                                        # the last due first
    "reply_later": (NEWSLETTER, "cy-inbox-02-thread-end.eml"),              # the last put aside first
}


@pytest.mark.parametrize("kind", LISTS)
def test_what_the_ai_said_of_a_message_is_on_its_row_in_every_list(app, world, marked, kind):
    """Its summary, its next step and what they ask of a person, which the reader shows of the row it was opened from."""
    with app.stopped(), store.write() as c:
        for name in LISTS[kind]:
            store.save_summary(c, world.pk(name), f"What {name} says.", 4, "action-needed", f"Answer {name}", "stub",
                               "2026-11-02T11:00:00+00:00")
    for name, row in zip(LISTS[kind], app.rows(kind), strict=True):
        assert (row["summary"], row["action"]) == (f"What {name} says.", f"Answer {name}")
        assert row["needs_you"] == row["reply_worthy"] == (not row["junk"])     # junk asks nothing, whatever was said of it


@pytest.mark.parametrize("kind", LISTS)
def test_a_list_that_isnt_a_folder_holds_what_was_marked_for_it(app, world, marked, golden, kind):
    rows = app.rows(kind)
    golden.note(kind, rows)
    assert keys(rows) == named(world, *LISTS[kind])
    for account in (w.ADA, w.BEA, w.CY):
        assert app.rows(kind, account=account) == [row for row in rows if row["account"] == account]


def test_a_list_that_isnt_a_folder_is_as_it_opened_until_it_hears_the_change_and_is_sent_only_that(app, world):
    assert app.command("mute", world.copy(CONFIRM)).status == 200
    held = HeldList(app, "muted", account=w.ADA)
    assert held.hear() is None
    assert app.command("mute", world.copy(CI)).status == 200
    assert held.show(0, 10) is None and keys(held.rows) == named(world, CONFIRM)
    batch = held.hear()
    assert batch["moved"] == [{"from": 0, "to": 1, "count": 1}] and list(sent(batch)) == [0]
    assert keys(held.rows) == named(world, CI, CONFIRM)


# -- a search ----------------------------------------------------------------------------------------------------------

def quokkas(world, n):
    """`n` more messages in Ada's Inbox a search for "quokka" finds, synced as one."""
    for i in range(n):
        world.server.deliver(w.ADA, "INBOX", w.variant(CONFIRM, Message_ID=f"<found-{i}@example.test>",
                                                       Subject=f"Quokka {i}"))
    world.sync(w.ADA, "INBOX")


def test_a_message_a_search_finds_is_the_contracts_row(app, golden):
    golden.note("lunch, everywhere", app.search("lunch"))
    golden.note("the Feed", app.search("is:newsletter", account=w.ADA, lane="feed"))


@pytest.mark.parametrize("q, account, fits", [
    ("is:unread", None, "seen=0"),
    ("is:unread", w.BEA, "seen=0"),
    ("is:starred", None, "flagged=1"),
    ("in:Archive", None, "folder='Archive'"),
    ("in:Drafts", None, "folder='Drafts'"),                                 # Ada's has two copies of one message
])
def test_a_search_holds_every_message_that_fits_once_the_newest_first(app, q, account, fits):
    fitting = store.q(f"SELECT message_key AS key FROM messages WHERE {fits} AND account LIKE ? "
                      "GROUP BY key ORDER BY max(ts) DESC", account or "%")
    assert keys(app.search(q, **({"account": account} if account else {}))) == keys(fitting) != []


def test_a_search_sends_only_the_rows_a_shell_lacks(app, world):
    quokkas(world, 160)
    held = HeldList(app, "search", q="quokka", count=20)
    assert (held.total, held.batch["held_first"], held.batch["held_count"]) == (160, 0, 100)
    assert held.show(10, 20) is None
    assert [(run["first"], len(run["rows"])) for run in held.show(50, 20)["ranges"]] == [(100, 50)]
    assert {row["subject"] for row in held.whole()} == {f"Quokka {i}" for i in range(160)}


def test_a_window_holding_a_result_filed_off_is_not_found_until_the_search_hears_of_it(app, world):
    quokkas(world, 160)
    held = HeldList(app, "search", q="quokka", account=w.ADA, lane="papertrail", first=100, count=30)
    gone = held.at[120]
    held.show(0, 20)
    assert app.file("trash", gone).status == 200
    app.settle()
    assert app.post("/api/view/show", {"view": held.view, "shown": {"first": 100, "count": 30}}).status == 404
    batch = held.hear()                                                     # at the window asked last
    assert (batch["total"], batch["held_first"], batch["held_count"]) == (159, 50, 109)
    new = app.search("quokka", account=w.ADA, lane="papertrail")
    assert held.holds(new) and gone["key"] not in keys(new)


def test_a_search_with_nothing_typed_finds_nothing_and_one_the_index_wont_read_is_refused(app):
    assert app.search("  ") == []
    r = app.open("search", q="lunch\x00quilt")
    assert (r.status, r.json) == (400, problems.refused("bad query"))


def test_a_message_read_from_a_search_for_unread_mail_stays_until_the_reader_moves_on(app, world):
    held = HeldList(app, "search", q="is:unread")
    unread = keys(held.rows)
    first, second = held.rows[2:4]
    assert app.flag("seen", first).status == 200
    held.hear(first)
    assert keys(held.rows) == unread, "read, it stands where it did"
    # Mail that lands above it moves it down with the rest, and it is still the one row of its message.
    world.deliver(w.ADA, "INBOX", w.variant(CONFIRM, Message_ID="<late@example.test>", Subject="Late",
                                            Date="Mon, 02 Nov 2026 11:59:00 +0000"))
    held.hear(first)
    late = held.rows[0]
    assert late["subject"] == "Late" and keys(held.rows) == [late["key"], *unread]
    # The reader moves on to the next: the first leaves, and that one stays in its turn, until the reader closes.
    assert app.flag("seen", second).status == 200
    held.hear(second)
    assert keys(held.rows) == [late["key"], *(key for key in unread if key != first["key"])]
    held.hear()
    assert keys(held.rows) == [late["key"], *(key for key in unread if key not in (first["key"], second["key"]))]


def test_a_message_filed_from_a_search_or_never_found_by_it_is_held_by_none(app, world):
    held = HeldList(app, "search", q="is:unread")
    unread, receipt, elsewhere = keys(held.rows), world.copy(RECEIPT), world.copy(CI)
    assert receipt["key"] in unread and elsewhere["key"] not in unread
    assert app.flag("seen", receipt).status == 200
    assert app.file("archive", receipt).status == 200
    app.settle()
    held.hear(receipt)
    assert keys(held.rows) == [key for key in unread if key != receipt["key"]]
    held.hear(elsewhere)                                                # another list's message, open as this one hears
    assert elsewhere["key"] not in keys(held.rows)


# -- the brief's lists -------------------------------------------------------------------------------------------------

def assessed(app, world, *verdicts):
    """What triage made of these messages: each a name, how it weighs, its category and the step it asks for."""
    with app.stopped(), store.write() as c:
        for name, importance, category, action in verdicts:
            store.save_summary(c, world.pk(name), "A summary.", importance, category, action, "stub",
                               "2026-11-02T11:00:00+00:00")


def test_the_brief_lists_what_needs_you_once_a_conversation_and_what_is_safe_to_file(app, world, golden):
    assessed(app, world, (CONFIRM, 4, "info", "Confirm the table for four"), (LUNCH, 5, "info", "Say which day"),
             (INVITE, 4, "info", ""), (RECEIPT, 4, "info", ""), (NEWSLETTER, 1, "newsletter", ""),
             (CI, 1, "notification", ""), (CLIENT, 1, "info", ""))
    needs, tidy = app.rows("needs_you"), app.rows("safe_to_file")
    golden.note("what needs you", needs)
    golden.note("what is safe to file", tidy)
    assert keys(needs) == named(world, LUNCH, INVITE, RECEIPT)              # the weightiest first, then the newest
    assert keys(tidy) == named(world, CLIENT)                               # light, asking nothing, and no newsletter


def test_the_briefs_list_hears_mail_filed_and_lets_it_go(app, world):
    assessed(app, world, (CONFIRM, 4, "info", "Confirm the table for four"), (INVITE, 5, "info", "Answer the invite"))
    held = HeldList(app, "needs_you")
    assert keys(held.rows) == named(world, INVITE, CONFIRM)
    assert app.file("archive", world.copy(INVITE)).status == 200
    app.settle()
    batch = held.hear()
    assert (batch["ranges"], batch["moved"]) == ([], [{"from": 1, "to": 0, "count": 1}])
    assert keys(held.rows) == named(world, CONFIRM)


def triage(req):
    if not req.prompt.startswith("You are triaging ONE email"):
        return None
    urgent = "Subject: Contract draft v2" in req.prompt
    return fa.answer({"summary": "Wants an answer." if urgent else "For your information.",
                      "importance": 5 if urgent else 2, "category": "action-needed" if urgent else "info",
                      "action": "Reply today" if urgent else ""})


def test_a_topic_holds_the_mail_the_brief_named_for_it(app, world, ai):
    ai.responder = triage
    app.work("assess")
    ai.queue(fa.answer({"narrative": "Ivo's contract wants you.", "next": ["Answer Ivo"],
                        "groups": [{"label": "Contracts", "count": 1, "pks": [world.pk(CLIENT)]}]}))
    assert app.post("/api/briefing", {}).status == 200
    [row] = app.rows("topic", label="Contracts")
    assert copy_of(row) == world.copy(CLIENT)
    assert app.rows("topic", label="Nothing by that name") == []

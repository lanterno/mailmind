"""Warming folders beyond the Inbox over HTTP (`warm.warm_tick`, `work warm`): off unless asked for. An account asking
(`"warm_folders": true` in the file, while MAILMIND_WARM_FOLDERS is unset) has its Drafts synced every round, its archive
every second and its Sent every third; a Gmail account's All Mail holds its Inbox, so it isn't warmed. The variable, when
set, decides over the file. A sync round warms as it ends, after the Inbox.

Mail lands on the server here without a sync, so only warming brings it in.
"""
import itertools
import json
from datetime import timedelta
from email.utils import format_datetime

import pytest

import conftest
from fixtures import world as w
from server_constants import WARM_RECENT
import stored as store

LIKE = "ada-inbox-02-lunch-confirm.eml"


def asking(app, world, *emails):
    """These accounts' entries in the file ask to be warmed, written while the server is stopped."""
    path = world.dir / "mailmind.config.json"
    with app.stopped():
        written = json.loads(path.read_text())
        for entry in written["accounts"]:
            if entry["email"] in emails:
                entry["warm_folders"] = True
        path.write_text(json.dumps(written, indent=2))


def land(world, account, folder, tag):
    """One more message in `folder` on the server, which nothing here syncs. Its UID."""
    return world.server.deliver(account, folder, w.variant(LIKE, Message_ID=f"<{tag}@example.test>"))


def stored(account, folder, uid):
    c = store.conn()
    try:
        return c.execute("SELECT 1 FROM messages WHERE account=? AND folder=? AND uid=?",
                         (account, folder, uid)).fetchone() is not None
    finally:
        c.close()


def store_holds(account, folder):
    """How many of `account`'s messages are stored in `folder`."""
    c = store.conn()
    try:
        return c.execute("SELECT count(*) FROM messages WHERE account=? AND folder=?", (account, folder)).fetchone()[0]
    finally:
        c.close()


def examined(world, since, account):
    """The folders `account`'s sessions opened since `since`, in order."""
    return [str(c["args"][0]) for c in world.server.commands[since:]
            if c["user"] == account and c["command"] in ("SELECT", "EXAMINE")]


def logins(world, since):
    """Whose servers were asked anything since `since`."""
    return {c["user"] for c in world.server.commands[since:] if c["command"] == "LOGIN"}


@pytest.fixture
def warming_off(monkeypatch):
    """MAILMIND_WARM_FOLDERS=0 in the server's environment as it starts."""
    monkeypatch.setenv("MAILMIND_WARM_FOLDERS", "0")


@pytest.fixture
def warming_bea(monkeypatch):
    """MAILMIND_WARM_FOLDERS naming Bea, and an entry that is no address, which names no one."""
    monkeypatch.setenv("MAILMIND_WARM_FOLDERS", f" {w.BEA}, not-an-address ")


def test_nothing_beyond_the_inbox_is_warmed_unless_asked(app, world):
    uid = land(world, w.ADA, "Drafts", "draft-unasked")
    since = world.mark()
    app.work("warm")
    assert not stored(w.ADA, "Drafts", uid)
    assert world.server.commands[since:] == []             # not even a LIST


def test_an_account_asking_has_its_drafts_every_round_its_archive_every_second_and_its_sent_every_third(app, world):
    asking(app, world, w.ADA)
    since = world.mark()
    rounds, listed = [], []
    for n in range(1, 5):
        landed = {folder: land(world, w.ADA, folder, f"{folder.lower()}-{n}") for folder in ("Drafts", "Archive", "Sent")}
        began = world.mark()
        app.work("warm")
        rounds.append(sorted(folder for folder, uid in landed.items() if stored(w.ADA, folder, uid)))
        listed.append(bool([c for c in world.server.commands[began:] if c["command"] == "LIST"]))
    assert rounds == [["Drafts"], ["Archive", "Drafts"], ["Drafts", "Sent"], ["Archive", "Drafts"]]
    # Which folder plays each part was found in the first round and kept; and no one else was asked anything.
    assert listed == [True, False, False, False]
    assert logins(world, since) == {w.ADA}


def test_a_gmail_accounts_all_mail_holds_its_inbox_so_it_isnt_warmed(app, world):
    asking(app, world, w.CY)
    since = world.mark()
    for _ in range(6):
        app.work("warm")
    assert set(examined(world, since, w.CY)) == {"[Gmail]/Drafts", "[Gmail]/Sent Mail"}


def test_the_variable_off_warms_no_one_whatever_the_file_asks(warming_off, app, world):
    asking(app, world, w.ADA)
    uid = land(world, w.ADA, "Drafts", "draft-variable-off")
    since = world.mark()
    app.work("warm")
    assert not stored(w.ADA, "Drafts", uid)
    assert world.server.commands[since:] == []


def test_the_variable_names_the_accounts_warmed_over_the_file(warming_bea, app, world):
    asking(app, world, w.ADA)
    ada, bea = land(world, w.ADA, "Drafts", "draft-ada"), land(world, w.BEA, "Drafts", "draft-bea")
    since = world.mark()
    app.work("warm")
    assert (stored(w.ADA, "Drafts", ada), stored(w.BEA, "Drafts", bea)) == (False, True)
    assert logins(world, since) == {w.BEA}


def test_a_sync_round_warms_as_it_ends_after_the_inbox(app, world):
    asking(app, world, w.ADA)
    inbox, draft = land(world, w.ADA, "INBOX", "inbox-then-draft"), land(world, w.ADA, "Drafts", "draft-after-inbox")
    since = world.mark()
    assert app.post("/api/refresh", {}).json["ok"]
    app.settle()
    assert stored(w.ADA, "INBOX", inbox) and stored(w.ADA, "Drafts", draft)
    assert examined(world, since, w.ADA) == ["INBOX", "Drafts"]


def test_a_drafts_folder_another_client_renamed_is_forgotten_and_the_one_that_plays_it_now_warmed(app, world):
    asking(app, world, w.ADA)
    before = land(world, w.ADA, "Drafts", "draft-before")
    app.work("warm")                                       # the parts found: Drafts plays the drafts'
    assert stored(w.ADA, "Drafts", before)
    with world.server.lock:
        world.server.accounts[w.ADA].mailboxes.pop("Drafts")
    world.server.add_folder(w.ADA, "Drafts 2026", "\\Drafts")
    uid = land(world, w.ADA, "Drafts 2026", "draft-renamed")
    app.work("warm")                                       # Drafts found gone: forgotten, and the parts let go
    assert store_holds(w.ADA, "Drafts") == 0
    since = world.mark()
    app.work("warm")
    assert stored(w.ADA, "Drafts 2026", uid)
    assert "Drafts" not in examined(world, since, w.ADA), "a folder gone isn't asked for round after round"


# ── a folder whose UIDs don't follow its dates (#121) ───────────────────

OLDER = 40                                                 # how many more messages it holds than a first warming reads


def numbered_newest_first(world):
    """Ada's Archive as Proton Bridge numbers the mail it finds when it is set up: UID 1 the newest, an hour old, and
    each after it an hour older. How many it holds."""
    with world.server.lock:
        world.server.mailbox(w.ADA, "Archive").messages.clear()
    world.server.renumber(w.ADA, "Archive")
    for n in range(1, WARM_RECENT + OLDER + 1):
        came = conftest.NOW - timedelta(hours=n)
        world.server.deliver(w.ADA, "Archive", f"From: Lin <lin@example.test>\nTo: {w.ADA}\nSubject: Note {n}\n"
                             f"Date: {format_datetime(came)}\nMessage-ID: <archived-{n}@example.test>\n\nNote {n}\n")
    return WARM_RECENT + OLDER


def archive(app):
    """Two rounds, the second of which reads the archive. The UIDs stored of it, in order."""
    app.work("warm")
    app.work("warm")
    return archived()


def archived():
    c = store.conn()
    try:
        return [r["uid"] for r in c.execute("SELECT uid FROM messages WHERE account=? AND folder='Archive' ORDER BY uid",
                                            (w.ADA,))]
    finally:
        c.close()


def headers_fetched(world, since):
    """How many FETCHes of headers Ada's server was sent since `since`."""
    return len([c for c in world.server.commands[since:] if c["command"] == "UID FETCH" and "HEADER.FIELDS" in c["line"]])


def test_a_first_warming_reads_the_newest_mail_by_its_date_though_its_uids_are_the_lowest(app, world):
    asking(app, world, w.ADA)
    held = numbered_newest_first(world)
    newest = list(range(1, WARM_RECENT + 1))
    assert archive(app) == newest
    # What it left out is older mail, not new: the next rounds don't take it for mail that has just come.
    since = world.mark()
    assert archive(app) == newest
    assert headers_fetched(world, since) == 0
    came = land(world, w.ADA, "Archive", "filed-since")
    assert came == held + 1
    assert archive(app) == [*newest, came]


def test_a_folder_warmed_by_its_highest_uids_before_is_read_once_more_for_its_newest(app, world):
    asking(app, world, w.ADA)
    held = numbered_newest_first(world)
    archive(app)
    # As a version before #121 left it: its highest UIDs, the weeks before Bridge was set up missing.
    with app.stopped():
        c = store.conn()
        with c:
            c.execute("DELETE FROM messages WHERE account=? AND folder='Archive' AND uid<=?", (w.ADA, OLDER))
            store.set_scan_state(c, w.ADA, "Archive", "recent")
        c.close()
    assert archived() == list(range(OLDER + 1, WARM_RECENT + 1))
    came = land(world, w.ADA, "Archive", "filed-since")    # an old message by its date, but new to the folder
    assert came == held + 1
    whole = [*range(1, WARM_RECENT + 1), came]
    assert archive(app) == whole
    since = world.mark()
    assert archive(app) == whole
    assert headers_fetched(world, since) == 0, "once is enough"


def test_a_first_warming_cut_off_part_way_is_read_again_whole(app, world):
    asking(app, world, w.ADA)
    numbered_newest_first(world)
    asked = itertools.count(1)
    app.work("warm")
    # The first step's headers take two FETCHes, so the third is the second step's.
    world.server.drop("UID FETCH", user=w.ADA, when=lambda args: "HEADER.FIELDS" in str(args) and next(asked) == 3)
    app.work("warm")
    assert archived() == list(range(1, 501)), "the newest first"
    assert archive(app) == list(range(1, WARM_RECENT + 1))

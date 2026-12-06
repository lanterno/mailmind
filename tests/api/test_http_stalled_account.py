"""An account whose server never answers holds up no other account's work, over HTTP: with a gate for each account
(`mm_mailbox::gates`), Bea's server taking a command and saying nothing delays
only what is asked of Bea. A draft whose old copy is in another account waits only for those two accounts' gates.

The server answers each request on a thread of its own, so a request that waits on Bea's server holds her gate while the
test asks for Ada's mail, and nothing here is timed: Ada's work is done while Bea's request still waits, and what must
not happen would take as long as a session waits for an answer, a minute (`fetching::TIMEOUT_SECONDS`, `server_ops`'
`SESSION_TIMEOUT`). `app.work` runs a job's pass on the launcher's one protocol thread, so two passes never run side by
side there; the pass of the change queue that is held up below is the app's own (`MailCommands::drain`), as its worker
runs it. `core/crates/mm-server/tests/gates.rs` holds the gates alone: a held gate turns away its own account's job and
lets another account's in.
"""
import threading
from urllib.parse import urlencode

import stored
from fixtures import world as w
from waiting import wait_until
from world_helpers import server_boxes

BEAS = "bea-inbox-01-client.eml"
CYS = "cy-inbox-03-unrelated.eml"
RECEIPT, NEWSLETTER, BUILD = "ada-inbox-05-receipt.eml", "ada-inbox-03-newsletter.eml", "ada-inbox-04-ci.eml"


def body_of(world, name):
    return "/api/message/body?" + urlencode(world.copy(name))


def queued(account):
    return [r["id"] for r in stored.q("SELECT id FROM mail_commands WHERE account=? AND state='queued' ORDER BY id",
                                      account)]


def test_a_server_that_never_answers_holds_up_no_other_accounts_clicks_syncs_or_queued_changes(app, world):
    with app.stopped():
        world.cut_off(world.pk(BEAS), world.pk(BUILD))         # each body to be asked of its server as it opens
    world.server.stall("EXAMINE", user=w.BEA)                   # Bea's server takes the login, then says nothing
    hung = threading.Thread(target=app.get, args=(body_of(world, BEAS),), name="opens-beas-message", daemon=True)
    hung.start()
    try:
        assert wait_until(lambda: world.server.commands_for(w.BEA, "EXAMINE")), "Bea's open never reached her server"
        # A click, and its try after the answer (Bea's open is still being answered, so nothing settles).
        filed = app.post("/api/archive", world.copy(RECEIPT))
        assert (filed.status, filed.json["msg"]) == (200, "archived")
        assert wait_until(lambda: server_boxes(world, RECEIPT) == [(w.ADA, "Archive")], timeout=10)
        # A change that had to queue, and the pass of the worker that carries it.
        world.server.drop("UID MOVE", user=w.ADA)
        assert app.post("/api/trash", world.copy(NEWSLETTER)).json["status"] == "accepted"
        assert wait_until(lambda: queued(w.ADA), timeout=10), "its try left it to the worker"
        app.work("commands")
        assert (server_boxes(world, NEWSLETTER), queued(w.ADA)) == ([(w.ADA, "Trash")], [])
        # A sync of new mail.
        late = w.variant(NEWSLETTER, Message_ID="<issue-219@loom.example.test>", Subject="This week: six new patterns")
        uid = world.deliver(w.ADA, "INBOX", late)
        assert stored.q("SELECT 1 FROM messages WHERE account=? AND folder='INBOX' AND uid=?", w.ADA, uid)
        # A message opened, its body fetched on Ada's gate.
        opened = app.get(body_of(world, BUILD))
        assert (opened.status, opened.json["ok"]) == (200, True)
        assert world.server.commands_for(w.ADA, "UID FETCH")
        assert hung.is_alive(), "each came back while Bea's open still waits on her server"
    finally:
        world.server.release_stalls()
        hung.join(60)
    assert not hung.is_alive()


def test_a_queued_change_goes_while_an_older_one_waits_on_another_accounts_server_that_never_answers(app, world):
    for account, name in ((w.BEA, BEAS), (w.ADA, RECEIPT)):       # Bea's first: the worker goes oldest first
        world.server.drop("SELECT", user=account)
        assert app.post("/api/archive", world.copy(name)).json["status"] == "accepted"
        app.settle()
        assert queued(account), "its try found no server"
    since = world.mark()
    world.server.stall("SELECT", user=w.BEA)                     # from here on Bea's server says nothing
    worker = threading.Thread(target=app.work, args=("commands",), name="the-worker's-pass", daemon=True)
    worker.start()
    try:
        assert wait_until(lambda: [c for c in world.server.commands[since:]
                                   if (c["user"], c["command"]) == (w.BEA, "SELECT")]), "Bea's change was never tried"
        # Ada's takes a moment, and must not wait the minute Bea's session waits for an answer.
        went = wait_until(lambda: server_boxes(world, RECEIPT) == [(w.ADA, "Archive")], timeout=10)
        assert went, "Ada's queued change waits on Bea's server"
        assert worker.is_alive() or queued(w.BEA), "and Bea's still waits"
    finally:
        world.server.release_stalls()
        worker.join(90)
    assert not worker.is_alive()


def drafts_holding(world, account, words):
    with world.server.lock:
        return [m.raw for m in world.server.mailbox(account, "Drafts").messages.values()
                if "\\Deleted" not in m.flags and words in m.raw]


def test_a_draft_moved_to_another_account_waits_only_for_those_two_accounts_servers(app, world):
    # Saved in Ada's account, then sent from Bea's: the push lands it in Bea's Drafts and takes Ada's copy away, so it
    # holds both their gates, and only theirs, while Cy's server says nothing.
    draft = {"mode": "new", "to": ["lin@example.test"], "subject": "Swatch order", "text": "Two of each."}
    first = app.post("/api/draft", {**draft, "account": w.ADA}).json
    assert first["pushed"] is True and drafts_holding(world, w.ADA, b"Two of each."), first
    with app.stopped():
        world.cut_off(world.pk(CYS))
    world.server.stall("EXAMINE", user=w.CY)
    hung = threading.Thread(target=app.get, args=(body_of(world, CYS),), name="opens-cys-message", daemon=True)
    hung.start()
    try:
        assert wait_until(lambda: world.server.commands_for(w.CY, "EXAMINE")), "Cy's open never reached her server"
        moved = app.post("/api/draft", {**draft, "account": w.BEA, "text": "Three of each.",
                                        "draft_id": first["draft_id"], "base_version": first["version"]})
        assert (moved.status, moved.json["pushed"]) == (200, True), moved.json
        assert drafts_holding(world, w.BEA, b"Three of each.") and not drafts_holding(world, w.ADA, b"of each.")
        assert hung.is_alive(), "the save came back while Cy's open still waits on her server"
    finally:
        world.server.release_stalls()
        hung.join(60)
    assert not hung.is_alive()

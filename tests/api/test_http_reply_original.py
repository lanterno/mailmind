"""#33, stated as intended: a reply to a message whose text this Mac doesn't keep reads the original from its server, to
quote it, and keeps nothing of it. Writing a reply changes nothing about the mail it answers: keeping a message's text is
what opening it does (and the backfill, a little at a time), with all that keeping one means, and a reply is nearly
always written to a message just opened, whose text is kept already. The one it isn't costs a read of its server."""
from urllib.parse import urlencode

from fixtures import world as w
import stored as store

LUNCH = "ada-inbox-01-lunch.eml"


def without_its_text(app, world, name):
    """The message as a sync cut off left it: listed, with no text kept. Written while the server is stopped."""
    with app.stopped():
        c = store.conn()
        try:
            c.execute("UPDATE messages SET body_text=NULL, body_fetched=0 WHERE pk=?", (world.pk(name),))
            c.execute("DELETE FROM bodies WHERE message_pk=?", (world.pk(name),))
            c.commit()
        finally:
            c.close()


def kept(world, name):
    [row] = store.q("SELECT body_text, (SELECT count(*) FROM bodies WHERE message_pk=pk) AS whole FROM messages "
                    "WHERE pk=?", world.pk(name))
    return row["body_text"] is not None or row["whole"] > 0


def bodies_asked(world, since):
    return [(c["user"], c["mailbox"], int(c["args"][0])) for c in world.server.commands[since:]
            if c["command"] == "UID FETCH" and "BODY.PEEK[]" in c["line"].upper()]


def test_a_reply_reads_an_original_this_mac_doesnt_keep_from_its_server_and_keeps_none_of_it(app, world):
    without_its_text(app, world, LUNCH)
    since = len(world.server.commands)
    saved = app.post("/api/draft", {"account": w.ADA, "mode": "reply", "original_key": world.key(LUNCH),
                                    "to": ["lin@example.test"], "subject": "Re: Lunch on Thursday?",
                                    "text": "Thursday suits me.", "idempotency_key": "box-1"})
    assert saved.status == 200 and saved.json["ok"], saved.json
    # The original once, and the draft's own new copy, which its folder's lists show.
    [original, (_, folder, _)] = bodies_asked(world, since)
    assert (original, folder) == ((w.ADA, "INBOX", world.uid(LUNCH)), "Drafts")
    assert not kept(world, LUNCH)
    # Opening it is what keeps it.
    assert app.get("/api/message/body?" + urlencode(world.copy(LUNCH))).status == 200
    assert kept(world, LUNCH)

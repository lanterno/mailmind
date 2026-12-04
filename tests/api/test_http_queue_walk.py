"""A random walk over the change queue and Undo, over HTTP: under random filings, moves, flag changes, outages, refusals,
dropped connections, restarts, syncs, Undo, Retry, Discard and passes of the queue's worker, no change applies twice,
none lands once dropped, and no copy of a message is lost, on the server or in the lists. It holds what
docs/writes-and-undo.md says of the queue (`mm_mailbox::commands`) and of Undo (`mm_mailbox::undo`).

Each case is one seed: `random.Random(seed)` picks every step, so a seed walks the same way each time. A failure names
its seed and every step up to the one that broke, and `QUEUE_WALK_SEEDS=7,8 QUEUE_WALK_STEPS=200 uv run pytest
tests/api/test_http_queue_walk.py` walks other seeds, or further (not MAILMIND_*: conftest takes those out).

After every step:

- no message is on the server nowhere, and none is anywhere this step didn't ask it to go: a change that applied once
  doesn't apply again, and one dropped or undone never lands;
- a row is hidden (`pending_removal`) only by a change still on its way, and a move still on its way, whose message the
  server still has where it was, hides it: no command waits for a copy the lists still show;
- the Inbox's list is exactly the Inbox's rows that aren't hidden, and neither every Inbox as one list nor a search for
  a hidden message's subject shows a hidden row;
- a flag change still on its way shows on the row;
- the tray (`/api/pending`) counts what the queue holds, waiting and given up on;
- Undo with nothing to undo is the 404, an Undo that failed leaves its entry on the stack, and one that worked put back
  exactly what its action moved: each message it names is where it came from, on the server and listed, with the flags
  it had, and no other message moved or changed.

And every dozen steps or so, and as the walk ends, with the server back and the queue run dry (in at most eight passes)
and every folder synced and reconciled: nothing is hidden, each message is in one place on the server, and the rows and
each folder's list are that place, with the flags the server has.

What the walk found the server not to hold is at the end of this file, each as its smallest case, an
`xfail(strict=True)` stating the right behaviour, and the walk leaves just those out: a message whose half-made move an
Undo or a Discard gave back without asking the server is held, from then on, only to being somewhere it was asked to go
(`spoiled`), and a copy an Undo left behind unlisted is let be (`doubled`). Reconcile leaves alone a folder the server
says is empty, so each folder mail goes to holds a message that never moves.

The machine this replaces (Hypothesis, on the Python app's own functions) also crashed the process at chosen points:
before the server was asked, after it answered, before the local rows settled, and half way through accepting a
conversation. A served program can't be stopped at a line, so those are left out; `mm-mailbox/tests/command_queue.rs`
holds what a try that panics leaves, and a restart here holds that the queue and the stack outlive the process.
"""
import json
import os
import random
import re
from datetime import timedelta
from urllib.parse import quote

import pytest

import stored
from fixtures import world as w

LUNCH = ("ada-inbox-01-lunch.eml", "ada-inbox-02-lunch-confirm.eml")     # one conversation in the Inbox
NAMES = (*LUNCH, "ada-inbox-03-newsletter.eml", "ada-inbox-04-ci.eml", "ada-inbox-05-receipt.eml")
OPS = {"archive": "Archive", "trash": "Trash", "junk": "Junk"}
CLIENTS = "Clients"                                                     # a folder of Ada's own, to move to
FOLDERS = ("INBOX", "Archive", "Trash", "Junk", CLIENTS)
FRAGILE = ("SELECT", "UID MOVE", "UID COPY", "UID STORE", "UID EXPUNGE")
HALFWAY = ("UID STORE", "UID EXPUNGE")           # what a move by COPY does once the copy has landed
PAST_ANY_BACKOFF = timedelta(minutes=16)         # MailCommands' BACKOFF_CAP is 15 minutes
KEEP_FOR = timedelta(hours=24)                   # undo::KEEP_FOR

SEEDS = [int(s) for s in os.environ.get("QUEUE_WALK_SEEDS", "1,2,3,21,48,53").split(",")]
STEPS = int(os.environ.get("QUEUE_WALK_STEPS", "40"))
SETTLE_EVERY = 13

# What a step may be, and how often against the rest.
RULES = (("file", 6), ("move", 2), ("file_the_conversation", 2), ("flag", 4), ("undo", 6), ("discard", 2),
         ("retry", 2), ("outage_starts", 2), ("outage_ends", 2), ("server_refuses_the_next", 2),
         ("connection_drops_before_the_next", 2), ("connection_drops_after_the_next", 2), ("worker_passes", 6),
         ("sync", 2), ("restart", 1))


class Walk:
    def __init__(self, app, world, seed, has_move):
        self.app, self.world, self.server = app, world, world.server
        self.seed, self.pick = seed, random.Random(seed)
        self.taken = []               # every step so far, as it would be said
        self.server.add_folder(w.ADA, CLIENTS)
        # Reconcile leaves alone a folder the server says is empty while rows of it are stored (`reconcile::empty_search`),
        # so each folder mail is filed to holds one message that never moves.
        for folder in ("Junk", CLIENTS):
            self.server.deliver(w.ADA, folder, w.variant("ada-inbox-04-ci.eml", Subject=f"Kept in {folder}",
                                                         Message_ID=f"<kept-{folder.lower()}@example.test>"))
        if not has_move:
            self.server.without.add("MOVE")
        self.ids = {w.message_id(n): n for n in NAMES}
        self.mutation = 0
        self.down = False
        self.half_moved = False       # a move by COPY may have stopped halfway
        self.doubled = set()          # (name, folder): an Undo ran while the folder held two copies of the message
        self.spoiled = set()          # names an Undo or a Discard left as a try had left them on the server
        self.shifted = timedelta(0)   # how far the clock has moved
        self.heard = world.mark()     # how much of the fake server's log the steps so far account for
        self.was = {n: self.boxes(n) for n in NAMES}
        self.may = {}                 # name: where this step may put it, besides where it is

    # ── what's on the server, in the database and on the page ──────────

    def copies(self, name):
        """The message's copies on the server: (folder, flags) of each, sorted."""
        return sorted((box, tuple(flags)) for _, box, _, flags in self.world.where(name)["server"])

    def boxes(self, name):
        return {box for box, _ in self.copies(name)}

    def live(self, name):
        """Where it is on the server, but for a copy flagged \\Deleted: one whose EXPUNGE didn't happen, nearly gone."""
        return {box for box, flags in self.copies(name) if "\\Deleted" not in flags}

    def rows_of(self, name, folder=None):
        """The message's rows, hidden ones too."""
        found = stored.q("SELECT message_key AS key, folder, uid, seen, flagged, pending_removal FROM messages "
                         "WHERE account=? AND message_id=? ORDER BY folder, uid", w.ADA, w.message_id(name))
        return [r for r in found if folder in (None, r["folder"])]

    def in_inbox(self, name):
        """The message's copy in the Inbox as a request names one, if the lists show it."""
        shown = [r for r in self.rows_of(name, "INBOX") if r["pending_removal"] is None]
        return {k: shown[0][k] for k in ("key", "folder", "uid")} if shown else None

    def commands(self):
        return stored.q("SELECT * FROM mail_commands WHERE account=? ORDER BY id", w.ADA)

    def open_rows(self):
        return [r for r in self.commands() if r["state"] in ("queued", "running")]

    def stuck_rows(self):
        return [r for r in self.commands() if r["state"] == "error"]

    def stack(self):
        """The undo stack, oldest first: each entry as it was pushed."""
        return [json.loads(r["entry"]) for r in stored.q("SELECT entry FROM undo_entries ORDER BY id")]

    def listed(self, folder):
        """(folder, uid) of each row the page's list of Ada's `folder` shows."""
        said = self.app.get(f"/api/messages?account={w.ADA}&folder={quote(folder)}&limit=500")
        assert said.status == 200, (folder, said.status, said.body)
        return {(i["folder"], i["uid"]) for i in said.json["items"]}

    def stored_in(self, folder, hidden=False):
        """(folder, uid) of Ada's rows in `folder`: the ones the lists show, or the hidden ones."""
        which = "NOT NULL" if hidden else "NULL"
        return {(r["folder"], r["uid"]) for r in stored.q(
            f"SELECT folder, uid FROM messages WHERE account=? AND folder=? AND pending_removal IS {which}",
            w.ADA, folder)}

    # ── the walk ───────────────────────────────────────────────────────

    def say(self, step):
        """One more step taken, with what it changed on the server: the IMAP commands that write, as the fake heard them."""
        wrote = [line.removeprefix(w.ADA + " ") for line in self.world.writes(self.heard)]
        self.heard = self.world.mark()
        self.taken.append(step + "".join(f"\n       {line}" for line in wrote))
        print(f"{len(self.taken):3}. {self.taken[-1]}")

    def allow(self, name, *boxes):
        self.may.setdefault(name, set()).update(boxes)

    def allow_row(self, row):
        if row["kind"] != "flag" and row["message_id"] in self.ids:
            self.allow(self.ids[row["message_id"]], row["dest"] or OPS.get(row["kind"], row["dest"]))

    def walk(self, steps):
        names, weights = zip(*RULES)
        try:
            self.hold()
            for n in range(1, steps + 1):
                getattr(self, self.pick.choices(names, weights)[0])()
                self.hold()
                if n % SETTLE_EVERY == 0:
                    self.settle()
            self.settle()
        except AssertionError as broken:
            raise AssertionError(self.told(broken)) from broken

    # ── what a person asks ─────────────────────────────────────────────

    def file(self):
        name, op = self.pick.choice(NAMES), self.pick.choice(sorted(OPS))
        self.file_one(name, f"/api/{op}", OPS[op], {})

    def move(self):
        name, to = self.pick.choice(NAMES), self.pick.choice((CLIENTS, "Archive"))
        self.file_one(name, "/api/move", to, {"to": to})

    def file_one(self, name, path, dest, more):
        copy = self.in_inbox(name)
        if not copy or "INBOX" not in self.boxes(name):
            return self.say(f"(nothing to file: {name} isn't in the Inbox)")
        self.mutation += 1
        self.allow(name, dest)
        got = self.app.post(path, {**copy, **more, "mutation_id": f"m-{self.mutation}"})
        self.say(f"POST {path} {name} {more or ''} -> {got.status} {got.json.get('status') or got.json.get('msg')}")
        # Filed or the worker has it, gone, or the server said no.
        assert got.status in (200, 404, 409), got.json

    def file_the_conversation(self):
        name, op = self.pick.choice(NAMES), self.pick.choice(("archive", "trash"))
        copy = self.in_inbox(name)
        if not copy:
            return self.say(f"(no conversation to file: {name} isn't listed in the Inbox)")
        self.mutation += 1
        for member in (LUNCH if name in LUNCH else (name,)):
            self.allow(member, OPS[op])
        got = self.app.post(f"/api/thread/{op}", {**copy, "mutation_id": f"t-{self.mutation}",
                                                  "undo_group": f"walk-{self.seed}-{self.mutation}"})
        self.say(f"POST /api/thread/{op} {name} -> {got.status} "
                 f"{ {k: got.json.get(k) for k in ('count', 'failed', 'queued')} }")
        assert got.status in (200, 404, 409), got.json

    def flag(self):
        name, flag, on = self.pick.choice(NAMES), self.pick.choice(("flagged", "seen")), self.pick.choice((True, False))
        copy = self.in_inbox(name)
        if not copy:
            return self.say(f"(nothing to flag: {name} isn't listed in the Inbox)")
        self.mutation += 1
        got = self.app.post("/api/flag", {**copy, "flag": flag, "on": on, "mutation_id": f"f-{self.mutation}"})
        self.say(f"POST /api/flag {name} {flag}={on} -> {got.status} {got.json.get('status') or got.json.get('msg')}")
        assert got.status in (200, 404, 409), got.json

    def undo(self):
        stack = self.stack()
        top = stack[-1] if stack else {}
        commands = {r["id"]: r for r in self.commands()}
        back = {}                                      # each message the newest entry names: where it came from
        unheard = set()
        for moved in top.get("children", [top]):
            if moved.get("message_id") in self.ids:
                name, src = self.ids[moved["message_id"]], moved["src_folder"]
                back[name] = src
                self.allow(name, src)
                if self.reached_the_server_unheard(commands.get(moved.get("command"))):
                    unheard.add(name)
        before = {n: self.copies(n) for n in NAMES}
        got = self.app.post("/api/undo", {})
        self.say(f"POST /api/undo ({top.get('label', 'nothing')} {sorted(back)}) -> {got.status} "
                 f"{ {k: got.json.get(k) for k in ('reversed', 'failed', 'remaining')} }")
        after = self.stack()
        if not stack:
            assert got.status == 404 and got.json.get("empty") is True, got.json
            return
        if self.shifted < KEEP_FOR - timedelta(hours=1):          # no entry has aged off the stack
            assert got.status != 404, got.json
        if got.status != 200:
            # Refused, not found or failed (the route's 409 or 500): nothing left the stack.
            assert got.status in (404, 409, 500), got.json
            assert len(after) == len(stack) or got.status == 404, (got.json, stack, after)
            return
        self.spoiled |= unheard
        went = len(back) if "children" not in top else got.json["reversed"]
        assert got.json["remaining"] == len(after), (got.json, after)
        assert len(after) == len(stack) - (0 if got.json.get("failed") else 1), (got.json, stack, after)
        home = [n for n, src in back.items() if src in self.live(n) and self.in_inbox(n)]
        assert len(home) >= went - len(self.spoiled & set(back)), \
            f"undone, and not back where it came from: {back}, of which only {home} are: " + \
            f"{ {n: (self.copies(n), self.rows_of(n)) for n in back} }"
        for name in NAMES:
            if name not in back:
                assert self.copies(name) == before[name], f"an Undo of {sorted(back)} changed {name}"
                continue
            # Two copies in one folder, as a move by COPY that stopped halfway and was asked again leaves (see
            # test_an_undo_leaves_listed_the_copy_it_left_behind).
            folders = [box for box, _ in before[name]]
            self.doubled |= {(name, box) for box in folders if folders.count(box) > 1}
            if name in home and name not in self.spoiled and not self.half_moved:
                # Back in the one place it came from, with the flags it had.
                assert self.live(name) == {back[name]}, (name, self.copies(name))
                assert sorted({flags for _, flags in before[name]}) == sorted({flags for _, flags in self.copies(name)}), \
                    f"{name} came back with other flags: {before[name]} -> {self.copies(name)}"

    def reached_the_server_unheard(self, move):
        """Whether the move `move`, a row of the queue, isn't applied and yet its message has left where it was, or
        is flagged \\Deleted there: a try reached the server and its answer didn't come. An Undo or a Discard of it
        gives the row back and leaves the server as that try left it (the known bug of
        test_a_move_the_server_made_unheard_is_put_back), so from then on the walk holds that message only to being
        somewhere, and nowhere it wasn't asked to go."""
        name = self.ids.get(move["message_id"]) if move else None
        return bool(name and move["kind"] != "flag" and move["begun"] and not move["applied"]
                    and move["state"] != "done" and move["src_folder"] not in self.live(name))

    def discard(self):
        rows = self.open_rows() + self.stuck_rows()
        if not rows:
            return self.say("(nothing waits to discard)")
        row = self.pick.choice(rows)
        unheard = self.reached_the_server_unheard(row)
        got = self.app.post("/api/pending/discard", {"id": row["id"]})
        self.say(f"POST /api/pending/discard #{row['id']} ({row['kind']}, {row['state']}) -> {got.status}")
        assert got.status in (200, 404, 409), got.json
        if unheard and got.status == 200:
            self.spoiled.add(self.ids[row["message_id"]])

    def retry(self):
        rows = self.stuck_rows()
        if not rows:
            return self.say("(nothing given up on to retry)")
        row = self.pick.choice(rows)
        got = self.app.post("/api/pending/retry", {"id": row["id"]})
        self.say(f"POST /api/pending/retry #{row['id']} ({row['kind']}) -> {got.status}")
        assert got.status in (200, 404, 409), got.json

    # ── what the server and the process do ─────────────────────────────

    def outage_starts(self):
        if self.down:
            return self.say("(the server is away already)")
        self.down = True
        self.server.drop("SELECT", user=w.ADA, times=None)
        self.say("the server goes away: every SELECT drops the connection")

    def outage_ends(self):
        self.down = False
        self.server.clear_faults()
        self.say("the server is back, and every fault is over")

    def server_refuses_the_next(self):
        command = self.pick.choice(FRAGILE)
        self.half_moved = self.half_moved or command in HALFWAY
        self.server.fail(command, user=w.ADA)
        self.say(f"the server will refuse the next {command}")

    def connection_drops_before_the_next(self):
        command = self.pick.choice(FRAGILE)
        self.half_moved = self.half_moved or command in HALFWAY
        self.server.drop(command, user=w.ADA)
        self.say(f"the connection will drop before the next {command}")

    def connection_drops_after_the_next(self):
        command = self.pick.choice(FRAGILE)
        self.half_moved = self.half_moved or command in HALFWAY or command == "UID COPY"
        self.server.drop_after(command, user=w.ADA)
        self.say(f"the connection will drop after the next {command}, before its answer")

    def worker_passes(self, later=None):
        """One pass of the queue's worker, most often once every backoff has run out."""
        later = self.pick.random() < 0.75 if later is None else later
        if later:
            self.shifted += PAST_ANY_BACKOFF
            self.app.clock.shift(PAST_ANY_BACKOFF)
        for row in self.open_rows():
            self.allow_row(row)
        self.app.work("commands")
        self.say(f"a pass of the worker{', 16 minutes on' if later else ''}: "
                 f"{[(r['id'], r['kind'], r['state'], r['last_error']) for r in self.commands() if r['state'] != 'done']}")

    def sync(self):
        folder = self.pick.choice(FOLDERS)
        said = self.app.answer(f"work sync {json.dumps([w.ADA, folder])}")       # on a bad day it fails, and tries later
        self.say(f"a sync of {folder}: {said}")
        assert said == "ok" or said.startswith("failed sync"), said

    def restart(self):
        self.app.restart()
        self.say("the server stops and starts again")

    # ── what must hold ─────────────────────────────────────────────────

    def hold(self):
        self.no_message_went_anywhere_it_wasnt_asked_to()
        self.a_row_is_hidden_only_by_a_change_on_its_way_and_such_a_move_hides_its_row()
        self.no_list_shows_a_hidden_row()
        self.a_flag_change_on_its_way_shows_on_its_row()
        self.the_tray_counts_what_the_queue_holds()

    def told(self, broken):
        return (f"seed {self.seed}, {'with' if 'MOVE' not in self.server.without else 'without'} MOVE, "
                f"after {len(self.taken)} steps:\n" + "\n".join(f"{i:3}. {s}" for i, s in enumerate(self.taken, 1)) +
                f"\n{broken}")

    def no_message_went_anywhere_it_wasnt_asked_to(self):
        for name in NAMES:
            now = self.boxes(name)
            assert now, f"{name} is on the server nowhere"
            assert now <= self.was[name] | self.may.get(name, set()), \
                f"{name} was in {sorted(self.was[name])} and is in {sorted(now)}"
            self.was[name] = now                      # two, for a moment: a COPY landed, its answer didn't
        self.may = {}

    def a_row_is_hidden_only_by_a_change_on_its_way_and_such_a_move_hides_its_row(self):
        on_its_way = {r["id"]: r for r in self.open_rows()}
        hidden = stored.q("SELECT folder, uid, message_id, pending_removal FROM messages WHERE pending_removal IS NOT NULL")
        stray = [r for r in hidden if r["pending_removal"] not in on_its_way]
        assert not stray, f"hidden by no change on its way: {stray}"
        hiding = {r["pending_removal"] for r in hidden}
        for id_, row in on_its_way.items():
            name = self.ids.get(row["message_id"])
            if row["kind"] == "flag" or row["applied"] or name is None:
                continue
            # A try whose answer was lost may have moved it already: then the folder's sync may have taken the row.
            if row["src_folder"] in self.boxes(name):
                assert id_ in hiding, f"#{id_} ({row['kind']}) is on its way and {name} isn't hidden: {self.rows_of(name)}"

    def no_list_shows_a_hidden_row(self):
        assert self.listed("INBOX") == self.stored_in("INBOX")
        hidden = {(w.ADA, folder, uid) for folder in FOLDERS for folder, uid in self.stored_in(folder, hidden=True)}
        every = self.app.get("/api/inboxes?limit=500").json["items"]
        assert not hidden & {(i["account"], i["folder"], i["uid"]) for i in every}, hidden
        for name in NAMES:
            if any(r["pending_removal"] is not None for r in self.rows_of(name)):
                words = " ".join(sorted(re.findall(r"[A-Za-z]{4,}", self.subject(name)), key=len)[-2:])
                found = self.app.get(f"/api/search?scope=account&account={w.ADA}&q={quote(words)}").json["items"]
                assert not hidden & {(w.ADA, i["folder"], i["uid"]) for i in found}, (name, words, hidden)

    def subject(self, name):
        import email.parser
        return email.parser.BytesHeaderParser().parsebytes(w.raw(name)).get("Subject", "")

    def a_flag_change_on_its_way_shows_on_its_row(self):
        asked = {}                                    # (message, flag): the newest change still on its way
        for row in self.open_rows():
            if row["kind"] == "flag" and row["message_id"] in self.ids:
                for flag, on in json.loads(row["params"])["flags"].items():
                    asked[(self.ids[row["message_id"]], row["src_folder"], flag)] = on
        for (name, folder, flag), on in asked.items():
            for shown in self.rows_of(name, folder):
                assert bool(shown[flag]) is on, f"{name}'s {flag}={on} is on its way and its row says {shown}"

    def the_tray_counts_what_the_queue_holds(self):
        tray = self.app.get("/api/pending").json
        assert (tray["waiting"], tray["stuck"]) == (len(self.open_rows()), len(self.stuck_rows())), tray
        ours = {r["id"] for r in self.open_rows() + self.stuck_rows()}
        assert {i["id"] for i in tray["items"]} == ours, (tray, ours)

    def settle(self):
        """Everything over: the server back, the queue run dry, every folder caught up. Then the lists show each
        message where the server has it, with the flags the server has."""
        self.server.clear_faults()
        self.down = False
        self.say("settling: the server is back")
        for _ in range(8):
            if not self.open_rows():
                break
            self.worker_passes(later=True)
        assert not self.open_rows(), f"the queue didn't run dry: {self.open_rows()}"
        assert not stored.q("SELECT pk FROM messages WHERE pending_removal IS NOT NULL")
        for folder in FOLDERS:
            self.app.work("sync", w.ADA, folder)
        self.app.work("reconcile", w.ADA)
        self.app.settle()
        for name in NAMES:
            where = self.world.where(name)
            live = [s for s in where["server"] if "\\Deleted" not in s[3]]
            server = {(box, uid): flags for _, box, uid, flags in where["server"]}
            rows = {(r["folder"], r["uid"]): r for r in where["db"]}
            # One place. More only where a move by COPY stopped halfway and was then undone or dropped:
            # nothing can tell that copy from one put there on purpose, so it stays. A stray, never a loss.
            assert len(live) == 1 or (self.half_moved and live), (name, where)
            assert rows and set(rows) <= set(server), (name, where)
            if name not in self.spoiled:              # one of those may be listed only where it is flagged \\Deleted
                unlisted = {(name, box) for _, box, uid, _ in live if (box, uid) not in rows}
                assert unlisted <= self.doubled and len(unlisted) < len(live), (name, where)
            for at, row in rows.items():
                flags = server[at]
                assert (row["flagged"], row["seen"]) == ("\\Flagged" in flags, "\\Seen" in flags), (name, where)
        for folder in FOLDERS:
            assert self.listed(folder) == self.stored_in(folder), folder
        self.app.settle()
        self.was = {n: self.boxes(n) for n in NAMES}
        self.may = {}


@pytest.mark.parametrize("seed", SEEDS)
@pytest.mark.parametrize("has_move", [True, False], ids=["move", "copy-and-expunge"])
def test_no_change_applies_twice_and_no_copy_is_lost(app, world, seed, has_move):
    Walk(app, world, seed, has_move).walk(STEPS)


# ── what the walk found, each as its smallest case ─────────────────────────────

RECEIPT = "ada-inbox-05-receipt.eml"


def live_boxes(world, name):
    """The folders holding the message on the server, but for a copy flagged \\Deleted."""
    return [box for _, box, _, flags in world.where(name)["server"] if "\\Deleted" not in flags]


@pytest.mark.xfail(strict=True, reason="An Undo or a Discard of a move not yet applied gives its row back and asks no "
                   "server (Reversals::settled_with_command, MailCommands::discard), though `begun` says a try may have "
                   "reached one: where that try moved the message and its answer was lost, the message stays where "
                   "the move put it, or flagged \\Deleted in the Inbox with its copy filed, and the Inbox lists it (#93)")
@pytest.mark.parametrize("way_out", ["undo", "discard"])
@pytest.mark.parametrize("has_move", [True, False], ids=["move", "copy-and-expunge"])
def test_a_move_the_server_made_unheard_is_put_back(app, world, has_move, way_out):
    if has_move:
        world.server.drop_after("UID MOVE", user=w.ADA)           # it moves, and the answer never comes
    else:
        world.server.without.add("MOVE")
        world.server.drop("UID EXPUNGE", user=w.ADA)              # copied, and flagged \Deleted where it was
    assert app.post("/api/junk", world.copy(RECEIPT)).json["status"] == "queued"
    if way_out == "undo":
        assert app.post("/api/undo", {}).json["ok"]
    else:
        [waiting] = app.get("/api/pending").json["items"]
        assert app.post("/api/pending/discard", {"id": waiting["id"]}).json["ok"]
    # The Inbox lists it again, so the Inbox is where it is.
    assert [r["folder"] for r in world.where(RECEIPT)["db"]] == ["INBOX"]
    assert live_boxes(world, RECEIPT) == ["INBOX"]


@pytest.mark.xfail(strict=True, reason="An Undo forgets every row of the Message-ID in the folder its move went to "
                   "(Reversals::forget_left), a second copy's too, which is still there on the server; that folder's "
                   "next sync reads only what is new, so no list shows that copy again (#94)")
def test_an_undo_leaves_listed_the_copy_it_left_behind(app, world):
    world.server.without.add("MOVE")
    world.server.drop("UID STORE", user=w.ADA)                    # the copy lands in Archive, and the move stops there
    assert app.post("/api/archive", world.copy(RECEIPT)).json["status"] == "queued"
    [waiting] = app.get("/api/pending").json["items"]
    assert app.post("/api/pending/discard", {"id": waiting["id"]}).json["ok"]
    assert app.post("/api/archive", world.copy(RECEIPT)).json["msg"] == "archived"      # and a second copy with it
    app.work("sync", w.ADA, "Archive")
    assert app.post("/api/undo", {}).json["ok"]                   # one of the two goes back
    app.work("sync", w.ADA, "Archive")
    app.work("reconcile", w.ADA)
    where = world.where(RECEIPT)
    assert sorted(live_boxes(world, RECEIPT)) == ["Archive", "INBOX"]
    assert [(r["folder"], r["uid"]) for r in where["db"]] == [(box, uid) for _, box, uid, _ in where["server"]]

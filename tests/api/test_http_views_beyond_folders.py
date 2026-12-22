"""The page's other lists held as the core's views, over HTTP (`/api/view/open`, `visible` and `changed`): the views that
aren't folders (Snoozed, Muted, Waiting, Reply later, one account's or every account's), what a search finds and the
brief's lists (what needs you, what is safe to file, a topic), each holding the rows its own route lists, in its order,
each as the contract's row (`mm_app::MessageRow`, which `said` holds a route's row to), and hearing a change as a
folder's view does, sending only what moved. A search holds its order as it opened, as a
folder does: a window holding a result filed off since is not found until the view hears the change. A search the index
won't read is refused in its own words, and a list it doesn't know is a bad request."""
from urllib.parse import quote, urlencode

import pytest

from fakes import anthropic_api as fa
from fixtures import world as w
import stored as store

RECEIPT = "ada-inbox-05-receipt.eml"
LUNCH = "ada-inbox-01-lunch.eml"
CONFIRM = "ada-inbox-02-lunch-confirm.eml"
NEWSLETTER = "ada-inbox-03-newsletter.eml"
CI = "ada-inbox-04-ci.eml"
INVITE = "ada-inbox-06-outlook-invite.eml"
ARCHIVED = "ada-archive-01-old-thread.eml"
CLIENT = "bea-inbox-01-client.eml"

MARKED = {"snoozed": "__snoozed__", "muted": "__muted__", "waiting": "__waiting__", "replylater": "__replylater__"}


def opened(app, **body):
    r = app.post("/api/view/open", body)
    assert r.status == 200, r.json
    return r.json


def said(item):
    """What a route's row says of a copy, as the contract's row (`mm_app::MessageRow`) says it: a folder's, a view's that
    isn't one, a search's or the digest's. A row of Waiting or Reply later says what it waits on in place of when it
    came, as the page shows it; a field a route's row doesn't say (a search's or Snoozed's date, the digest's snippet)
    is left out."""
    row = {
        "key": item["key"], "account": item["account"], "folder": item["folder"], "uid": item["uid"],
        "sender": (item["from_name"] or "").strip() or (item["from_addr"] or "").strip(),
        "sender_address": (item["from_addr"] or "").strip(),
        "sent_to": [{"name": p["name"], "address": p["addr"]} for p in item["sent_to"]], "sent_to_more": item["sent_to_more"],
        "subject": item["subject"], "when": item.get("waiting_label") or item["when"], "unread": not item["seen"],
        "flagged": item["flagged"], "attachment": item["has_attach"], "thread": item["thread_id"] or "",
        "count": item.get("count", 1), "thread_count": item.get("thread_count") or item.get("count", 1),
        "needs_you": item.get("needs_you", False), "reply_worthy": item.get("reply_worthy", False),
        "action": (item.get("action") or "").strip(), "bucket": item["bucket"] or None,
    }
    for name, given in (("snippet", "snippet"), ("junk", "is_junk"), ("date", "ts"), ("summary", "summary")):
        if given in item:
            row[name] = item[given]
    if "snippet" in row:
        row["snippet"] = " ".join(row["snippet"].split())
    return row


def held_as(rows, items):
    """Whether a view's rows are the route's, in its order, each saying what the route's row says."""
    return len(rows) == len(items) and all({k: r[k] for k in said(it)} == said(it) for r, it in zip(rows, items))


def rows_of(batch):
    """A batch's rows in the list's order."""
    placed = {r["first"] + i: row for r in batch["ranges"] for i, row in enumerate(r["rows"])}
    return [placed[i] for i in sorted(placed)]


def window(app, view, first, count):
    r = app.post("/api/view/visible", {"view": view["view"], "first": first, "count": count})
    assert r.status == 200, r.json
    return r.json["batch"]


def changed(app, view):
    r = app.post("/api/view/changed", {"view": view["view"]})
    assert r.status == 200, r.json
    return r.json


def with_server_stopped(app, *statements):
    with app.stopped():
        c = store.conn()
        try:
            for sql, args in statements:
                c.execute(sql, args)
            c.commit()
        finally:
            c.close()


def followup(account, thread, kind, due):
    return ("INSERT OR REPLACE INTO followups(account, thread_id, kind, state, first_sent_ts, last_msg_ts, due_ts, created_at) "
            "VALUES(?,?,?,'due',1793500000,1793500000,?,'2026-11-01T00:00:00+00:00')", (account, thread, kind, due))


def every_view_marked(app, world):
    """A message of Ada's snoozed and one of Bea's, a thread of each muted, one pinned to reply to later, and two
    waiting on a reply."""
    assert app.post("/api/snooze", {**world.copy(RECEIPT), "preset": "tomorrow"}).status == 200
    assert app.post("/api/snooze", {**world.copy(CLIENT), "preset": "next_week"}).status == 200
    assert app.post("/api/mute", world.copy(CONFIRM)).status == 200
    assert app.post("/api/replylater", {"account": w.ADA, "thread_id": world.row(INVITE)["thread_id"]}).status == 200
    with_server_stopped(app, followup(w.ADA, world.row(CI)["thread_id"], "sent", 1793600000),
                        followup(w.ADA, world.row(LUNCH)["thread_id"], "received", 1793700000))


def route(app, folder, account=None):
    whose = f"account={quote(account)}&" if account else ""
    page = app.get(f"/api/messages?{whose}folder={quote(folder)}&limit=500").json
    assert not page["has_more"]
    return page


@pytest.mark.parametrize("account", [w.ADA, None])
@pytest.mark.parametrize("name", list(MARKED))
def test_a_view_that_isnt_a_folder_holds_the_rows_its_route_lists(app, world, name, account):
    every_view_marked(app, world)
    listed = route(app, MARKED[name], account)
    whose = {"account": account} if account else {}
    view = opened(app, list=name, **whose, first=0, count=20)
    assert view["total"] == listed["total"] > 0
    rows = rows_of(view["batch"])
    assert held_as(rows, listed["items"])
    assert all(r["date"] > 0 for r in rows)                             # Snoozed's route says none, its row does


def test_a_snoozed_view_over_every_account_names_each_rows_account(app, world):
    every_view_marked(app, world)
    view = opened(app, list="snoozed", first=0, count=20)
    assert {r["account"] for r in rows_of(view["batch"])} == {w.ADA, w.BEA}
    assert {r["account"] for r in rows_of(opened(app, list="snoozed", account=w.BEA, first=0, count=20)["batch"])} == {w.BEA}


def test_a_view_that_isnt_a_folder_hears_a_conversation_muted_and_sends_only_it(app, world):
    assert app.post("/api/mute", world.copy(CONFIRM)).status == 200
    view = opened(app, list="muted", account=w.ADA, first=0, count=20)
    [was] = rows_of(view["batch"])
    assert changed(app, view)["batch"] is None                        # as it was: nothing moved
    assert app.post("/api/mute", world.copy(CI)).status == 200
    heard = changed(app, view)["batch"]
    now = route(app, "__muted__", w.ADA)["items"]
    assert heard["total"] == len(now) == 2
    sent = rows_of(heard)
    [held] = [at for at, r in enumerate(now) if r["key"] == was["key"]]
    assert held_as(sent, [r for at, r in enumerate(now) if at != held])  # only the new row is sent
    assert [(m["from"], m["to"]) for m in heard["moved"]] == [(0, held)]


def test_a_view_that_isnt_a_folder_holds_what_it_had_until_it_hears_the_change(app, world):
    assert app.post("/api/mute", world.copy(CONFIRM)).status == 200
    view = opened(app, list="muted", account=w.ADA)
    assert app.post("/api/mute", world.copy(CI)).status == 200
    assert window(app, view, 0, 10)["total"] == 1
    assert changed(app, view)["batch"]["total"] == 2


def search(app, **asked):
    page = app.get(f"/api/search?{urlencode({**asked, 'limit': 200})}").json
    assert not page["has_more"]
    return page["items"]


@pytest.mark.parametrize("asked", [
    {"q": "lunch", "scope": "all"},
    {"q": "from:example.test", "scope": "account", "account": w.ADA},
    {"q": "is:unread", "scope": "all"},
    {"q": "lunch", "scope": "account", "account": w.ADA, "lane": "feed"},
])
def test_a_searchs_view_holds_what_its_route_finds_in_its_order(app, asked):
    found = search(app, **asked)
    view = opened(app, list="search", **asked, first=0, count=20)
    assert view["total"] == len(found) > 0
    rows = rows_of(view["batch"])
    assert held_as(rows, found)
    assert all(r["date"] > 0 and r["count"] == r["thread_count"] == 1 for r in rows)


def test_a_searchs_view_of_one_conversation_holds_only_it(app, world):
    thread = world.row(LUNCH)["thread_id"]
    found = search(app, q="lunch", scope="account", account=w.ADA, thread=thread)
    view = opened(app, list="search", q="lunch", scope="account", account=w.ADA, thread=thread, first=0, count=20)
    assert held_as(rows_of(view["batch"]), found) and {r["thread_id"] for r in found} == {thread}


def many(world, n):
    for i in range(n):
        world.server.deliver(w.ADA, "INBOX", w.variant(CONFIRM, Message_ID=f"<found-{i}@example.test>",
                                                       Subject=f"Quokka {i}"))
    world.sync(w.ADA, "INBOX")


def test_a_searchs_view_sends_only_the_rows_the_page_lacks(app, world):
    many(world, 160)
    found = search(app, q="quokka", scope="all") + app.get("/api/search?q=quokka&scope=all&limit=200&offset=200").json["items"]
    view = opened(app, list="search", q="quokka", scope="all", first=0, count=20)
    assert view["total"] == len(found) == 160
    assert (view["batch"]["held_first"], view["batch"]["held_count"]) == (0, 100)
    assert window(app, view, 10, 20) is None
    batch = window(app, view, 50, 20)
    assert [(r["first"], len(r["rows"])) for r in batch["ranges"]] == [(100, 50)]
    assert held_as(rows_of(batch), found[100:150])


def test_a_searchs_view_holds_its_order_and_a_window_holding_a_result_filed_off_is_not_found_until_it_hears(app, world):
    many(world, 160)
    view = opened(app, list="search", q="quokka", scope="account", account=w.ADA, lane="feed", first=0, count=20)
    gone = search(app, q="quokka", scope="account", account=w.ADA, lane="feed")[120]
    assert app.post("/api/trash", {k: gone[k] for k in ("key", "folder", "uid")}).status == 200
    app.settle()
    assert app.post("/api/view/visible", {"view": view["view"], "first": 100, "count": 30}).status == 404
    heard = changed(app, view)["batch"]                 # at the window last asked, its rows now
    now = search(app, q="quokka", scope="account", account=w.ADA, lane="feed")
    assert (heard["total"], heard["held_first"], heard["held_count"]) == (159, 50, 109)
    placed = {r["first"] + i: row for r in heard["ranges"] for i, row in enumerate(r["rows"])}
    assert held_as([placed[at] for at in range(120, 150)], now[120:150]) and gone not in now


def test_a_search_with_nothing_typed_is_a_view_with_no_rows(app):
    view = opened(app, list="search", q="  ", first=0, count=20)
    assert view["total"] == 0


def test_a_search_the_index_wont_read_is_refused_in_its_words(app):
    assert app.get("/api/search?scope=all&q=lunch%00quilt").status == 400
    r = app.post("/api/view/open", {"list": "search", "q": "lunch\x00quilt", "scope": "all"})
    assert (r.status, r.json["type"], r.json["detail"]) == (400, "/problems/refused", "bad query")


def assessed(world, name, importance, action="", category="info"):
    return ("INSERT OR REPLACE INTO assessments(message_key, summary, importance, category, action, model, created_at) "
            "VALUES(?,?,?,?,?,'stub','2026-11-02T11:00:00+00:00')", (world.key(name), "A summary.", importance, category,
                                                                      action))


def needing(items):
    """What needs you, as the brief lists it: the weightiest first, then the newest, a conversation once."""
    listed, out = set(), []
    for it in sorted((it for it in items if it["needs_you"]), key=lambda it: (-(it["importance"] or 0), -it["key"])):
        conversation = (it["account"], it["thread_id"] if it["thread_id"] is not None else f"message {it['key']}")
        if conversation not in listed:
            listed.add(conversation)
            out.append(it)
    return out


def test_the_briefs_lists_hold_what_needs_you_once_a_conversation_and_what_is_safe_to_file(app, world):
    with_server_stopped(app, assessed(world, CONFIRM, 4, action="Confirm the table for four"),
                        assessed(world, LUNCH, 5, action="Say which day"), assessed(world, INVITE, 4),
                        assessed(world, NEWSLETTER, 1, category="newsletter"), assessed(world, CI, 1, category="notification"),
                        assessed(world, CLIENT, 1))
    items = app.get("/api/digest").json["items"]
    needs = opened(app, list="brief", brief="needs_you", first=0, count=20)
    assert held_as(rows_of(needs["batch"]), needing(items))
    assert len({(r["account"], r["thread"]) for r in rows_of(needs["batch"])}) == needs["total"] >= 2
    tidy = [it for it in items if it["safe_to_file"]]
    view = opened(app, list="brief", brief="safe_to_file", first=0, count=20)
    assert view["total"] == len(tidy) == 1
    assert held_as(rows_of(view["batch"]), tidy)


def test_a_briefs_list_hears_mail_filed_and_lets_it_go(app, world):
    with_server_stopped(app, assessed(world, CONFIRM, 4, action="Confirm the table for four"),
                        assessed(world, INVITE, 5, action="Answer the invite"))
    view = opened(app, list="brief", brief="needs_you", first=0, count=20)
    assert view["total"] == 2
    assert app.post("/api/archive", world.copy(INVITE)).status == 200
    app.settle()
    heard = changed(app, view)["batch"]
    assert heard["total"] == 1 and rows_of(heard) == []
    assert [(m["from"], m["to"], m["count"]) for m in heard["moved"]] == [(1, 0, 1)]


def triage(req):
    if not req.prompt.startswith("You are triaging ONE email"):
        return None
    urgent = "Subject: Contract draft v2" in req.prompt
    return fa.answer({"summary": "Wants an answer." if urgent else "For your information.",
                      "importance": 5 if urgent else 2, "category": "action-needed" if urgent else "info",
                      "action": "Reply today" if urgent else ""})


def test_a_briefs_topic_holds_the_mail_the_brief_named_for_it(app, world, ai):
    ai.responder = triage
    app.work("assess")
    ai.queue(fa.answer({"narrative": "Ivo's contract wants you.", "next": ["Answer Ivo"],
                        "groups": [{"label": "Contracts", "count": 1, "pks": [world.pk(CLIENT)]}]}))
    assert app.post("/api/briefing", {}).status == 200
    view = opened(app, list="brief", brief="topic", label="Contracts", first=0, count=20)
    [row] = rows_of(view["batch"])
    assert {k: row[k] for k in ("key", "folder", "uid")} == world.copy(CLIENT)
    assert opened(app, list="brief", brief="topic", label="Nothing by that name")["total"] == 0


@pytest.mark.parametrize("body", [
    {"list": "starred"},
    {"list": "brief"},
    {"list": "brief", "brief": "later"},
    {"list": "brief", "brief": "topic"},
    {"list": "search", "q": 3},
    {"list": "muted", "account": 3},
])
def test_a_list_it_doesnt_know_is_a_bad_request(app, body):
    assert app.post("/api/view/open", body).status == 400


# -- the message open in the reader, held in a search -------------------------------------------------------------------

def searched(app, q):
    """A search's list on screen, by its view: its rows' keys as they stand, each change heard with the copy open."""
    view = opened(app, list="search", q=q, scope="all", first=0, count=50)
    rows = [r["key"] for r in rows_of(view["batch"])]

    def hears(keep=None):
        nonlocal rows
        r = app.post("/api/view/changed", {"view": view["view"], **({"keep": keep} if keep else {})})
        assert r.status == 200, r.json
        if batch := r.json["batch"]:
            now = {m["to"] + i: rows[m["from"] + i] for m in batch.get("moved") or [] for i in range(m["count"])}
            now.update({g["first"] + i: row["key"] for g in batch["ranges"] for i, row in enumerate(g["rows"])})
            rows = [now[at] for at in range(batch["total"])]
        return rows
    return rows, hears


def read(app, copy):
    assert app.post("/api/seen", {**copy, "seen": True}).status == 200


def test_a_message_read_from_a_search_for_unread_mail_stays_until_the_reader_moves_on(app, world):
    keys, hears = searched(app, "is:unread")
    found = {i["key"]: {k: i[k] for k in ("key", "folder", "uid")} for i in search(app, q="is:unread", scope="all")}
    first, second = keys[2], keys[3]
    read(app, found[first])
    assert hears(found[first]) == keys, "read, it stands where it did"
    # Mail that lands above it moves it down with the rest, and it is still the one row of its message.
    world.server.deliver(w.ADA, "INBOX", w.variant("ada-inbox-02-lunch-confirm.eml", Message_ID="<late@example.test>",
                                                   Subject="Late", Date="Mon, 02 Nov 2026 11:59:00 +0000"))
    app.work("sync", w.ADA, "INBOX")
    [late] = [k for k in hears(found[first]) if k not in keys]
    assert hears(found[first]) == [late, *keys]
    # The reader moves on to the next: the first leaves, and that one stays in its turn.
    read(app, found[second])
    assert hears(found[second]) == [late, *(k for k in keys if k != first)]
    assert hears() == [late, *(k for k in keys if k not in (first, second))]


def test_a_message_filed_from_a_search_or_never_found_by_it_is_held_by_none(app, world):
    keys, hears = searched(app, "is:unread")
    copy = world.copy(RECEIPT)
    assert copy["key"] in keys
    read(app, copy)
    assert app.post("/api/archive", copy).json["ok"]
    app.settle()
    assert hears(copy) == [k for k in keys if k != copy["key"]]
    # Another list's message, open as this search hears a change, was never among its results.
    elsewhere = world.copy(CI)
    assert elsewhere["key"] not in keys
    assert elsewhere["key"] not in hears(elsewhere)

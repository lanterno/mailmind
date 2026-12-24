"""What a POST's body has to be, before anything is done with it.

A body that isn't a JSON object is the bad request, on every route. What is in one is api/openapi.json's to say, field
by field, and test_http_declared_fields.py walks that; but a call of the core's contract (`mm_app`) has its body left to
the contract's own type, which the document only names (`left_to_the_contract`). So each of those calls is held here:
it is read with every field its type has, and refused with one more, one missing, one of another kind, a word outside
its closed set, or a body past its cap. The types written out of the contract for the page
(web/src/lib/contract.gen) say which fields those are.
"""
import copy
import json
import pathlib
import re

import pytest

import problems
import route_tables
from api.test_http_post_guards import raw_post
from contract import NOWHERE
from fixtures import world as w

GENERATED = pathlib.Path(__file__).resolve().parents[2] / "web" / "src" / "lib" / "contract.gen"


def left_to_the_contract():
    """The POSTs whose body the document leaves to the contract, each by its path with the contract's type the document
    names: those whose schema is no model of the document's own (`$ref`)."""
    schemas = {path: operation.get("requestBody", {}).get("content", {}).get("application/json", {}).get("schema")
               for method, path, operation in route_tables.every_route() if method == "POST"}
    return {path: re.search(r"`(\w+)`", schema["description"])[1] for path, schema in schemas.items()
            if schema is not None and "$ref" not in schema}


def calls(named=NOWHERE, account=w.ADA, said="Archive", *, view=1, group=None, retried=1, discarded=1):
    """Every call of the contract's, as (its path, a body with every field its type has): each command and each list,
    about the copy `named` and `account`, with `said` wherever a person's own words go. The rest name what a call may be
    about: a view, what an Undo takes back (`group`, or `said`), and the changes in the tray asked again and dropped. A
    command that lifts what another does comes right after it."""
    row = {"copy": named, "conversation": {"account": account, "thread_id": said}}
    rows, shown, of = [row], {"first": 0, "count": 5}, {"account": account}
    commands = [
        {"command": "file", "verb": "archive", "rows": rows},
        {"command": "move", "to": said, "rows": rows},
        {"command": "flag", "flag": "seen", "on": True, "rows": rows},
        {"command": "opened", "rows": rows},
        {"command": "snooze", "when": {"until": said}, "rows": rows},
        {"command": "snooze", "when": {"preset": "tomorrow"}, "rows": rows},
        {"command": "unsnooze", "rows": rows},
        {"command": "mute", "rows": rows},
        {"command": "unmute", "rows": rows},
        {"command": "reply_later", "on": True, "rows": rows},
        {"command": "dismiss_follow_up", "rows": rows},
        {"command": "undo", "group": group or said},
        {"command": "retry_change", "id": retried},
        {"command": "discard_change", "id": discarded}]
    lists = [
        {"kind": "folder", **of, "folder": said, "grouped": True, "only": "unread"},
        {"kind": "inboxes", "grouped": True, "only": "unread"},
        *({"kind": kind, **of} for kind in ("snoozed", "muted", "waiting", "reply_later")),
        {"kind": "search", "q": said, **of, "thread": said, "lane": "feed"},
        {"kind": "needs_you"}, {"kind": "safe_to_file"}, {"kind": "topic", "label": said}]
    return [*(("/api/command", command) for command in commands),
            *(("/api/view/open", {"list": each, "keep": row, "shown": shown}) for each in lists),
            ("/api/view/show", {"view": view, "shown": shown}), ("/api/view/hear", {"view": view, "keep": row}),
            ("/api/view/close", {"view": view}), ("/api/view/row", {**of, **named})]


# ── a call's body, taken apart ───────────────────────────────────────────────────────────────────────────────────────

# The fields a call may leave out, or give as null but for a flag: what a list is held to, the reader's row, a row's
# conversation, an Undo's group.
OPTIONAL = {"conversation", "group", "grouped", "keep", "lane", "only", "thread"}
FLAGS = {"grouped"}         # false where left out, and never null
CLOSED = {"command", "flag", "kind", "only", "preset", "verb", "lane"}
NATURAL = {"count", "first", "view"}


def nodes(value, at=()):
    """Every value in a body, the body itself first, as (the way to it, the value)."""
    yield at, value
    held = value.items() if isinstance(value, dict) else enumerate(value) if isinstance(value, list) else ()
    for step, inner in held:
        yield from nodes(inner, (*at, step))


def parent(body, at):
    for step in at[:-1]:
        body = body[step]
    return body


def with_(body, at, value):
    """`body` with `value` at the place `at` names."""
    if not at:
        return value
    changed = copy.deepcopy(body)
    parent(changed, at)[at[-1]] = value
    return changed


def without(body, at):
    changed = copy.deepcopy(body)
    del parent(changed, at)[at[-1]]
    return changed


def may_be_left_out(path, body, at):
    """Whether the contract reads the call without this field: an account where any will do, and of a message's key and
    uid in its folder the one that isn't given."""
    name = at[-1]
    return name in OPTIONAL or (path, name) in {("/api/view/row", "key"), ("/api/view/row", "uid")} \
        or name == "account" and parent(body, at).get("kind", "folder") != "folder"


def may_be_null(path, body, at):
    """Whether the contract reads the call with null in this field: as it does one left out, but for a flag."""
    return may_be_left_out(path, body, at) and at[-1] not in FLAGS


def of_another_kind(name, value):
    """Values a field that holds `value` doesn't take. A number is never read out of text or cut to a whole one."""
    if isinstance(value, bool):
        return [1, "true", {}]
    if isinstance(value, int):
        return ["7", 1.5, True, 10 ** 30, *([-1, 1 << 32] if name in NATURAL else [])]
    if isinstance(value, str):
        return [1.5, True, {"a": 1}, *([] if name == "until" else [5])]     # a time is its seconds too
    return [5, "x", {} if isinstance(value, list) else []]


def bad(asked):
    """Which of `asked`, each (what is wrong, the response), wasn't the bad request."""
    return [(what, r.status, r.body) for what, r in asked if (r.status, r.body) != (400, problems.BAD_REQUEST)]


def fields():
    """Each field of each call, as (its path, the body, the way to the field, what it holds)."""
    return [(path, body, at, value) for path, body in calls() for at, value in nodes(body)
            if at and isinstance(at[-1], str)]


def shape(held):
    """An object by what tells its type: its word, where it is a command or a list, and the names of its fields."""
    return held.get("command") or held.get("kind"), frozenset(held)


def written(type_):
    """The shape of each object the contract's `type_` is or holds, read of the type as it is written for the page, and
    of each type that one names."""
    text = re.sub(r"/\*.*?\*/", "", (GENERATED / f"{type_}.ts").read_text(encoding="utf-8"), flags=re.S)
    text = text.split(f"export type {type_} = ")[1]
    objects = [re.findall(r'"?(\w+)"?\??: ([^,]+)', inside) for inside in re.findall(r"\{([^{}]*)\}", text)]
    found = {shape({name: value.strip('" ') for name, value in named}) for named in objects}
    return found.union(*(written(inner) for inner in re.findall(r"[A-Z]\w+", text)
                         if (GENERATED / f"{inner}.ts").exists()))


# ── the contract's calls ─────────────────────────────────────────────────────────────────────────────────────────────

def test_the_calls_held_here_are_every_one_the_contract_has_with_every_field_it_takes():
    """So a call, a command, a list or a field added tomorrow fails until it is in `calls`."""
    assert {path for path, _ in calls()} == set(left_to_the_contract())
    for path, type_ in left_to_the_contract().items():
        bodies = [body for by, body in calls() if by == path]
        held = {shape(value) for body in bodies for _, value in nodes(body) if isinstance(value, dict)}
        assert held == written(type_), path


def test_a_call_is_read_with_every_field_it_has_and_without_those_it_may_leave_out(app):
    """So that what the tests below see refused is refused for the one thing wrong with it."""
    asked = [(body, app.post(path, body)) for path, body in calls()]
    for path, body, at, _ in fields():
        if may_be_left_out(path, body, at):
            asked.append(((path, at, "left out"), app.post(path, without(body, at))))
        if may_be_null(path, body, at):
            asked.append(((path, at, "null"), app.post(path, with_(body, at, None))))
    # Mail that isn't there, a view that isn't open and a time that is none are the call's to refuse, in its own words.
    assert [(what, r.status) for what, r in asked if r.json == problems.BAD_REQUEST or r.status >= 500] == []


def test_a_field_the_contract_doesnt_name_is_a_bad_request(app):
    """At any depth: a name misspelled, or one from another version, is never passed over in silence."""
    objects = [(path, body, at, value) for path, body in calls() for at, value in nodes(body)
               if isinstance(value, dict)]
    assert bad(((path, at), app.post(path, with_(body, at, {**value, "surprise": 1})))
               for path, body, at, value in objects) == []


def test_a_field_left_out_is_a_bad_request(app):
    assert bad(((path, at), app.post(path, without(body, at)))
               for path, body, at, _ in fields() if not may_be_left_out(path, body, at)) == []


def test_a_field_of_another_kind_is_a_bad_request(app):
    wrong = [(path, body, at, junk) for path, body, at, value in fields()
             for junk in (*of_another_kind(at[-1], value), *([] if may_be_null(path, body, at) else [None]))]
    assert len(wrong) > 1000            # the walk reads the fields it holds
    assert bad(((path, at, junk), app.post(path, with_(body, at, junk))) for path, body, at, junk in wrong) == []


def test_a_word_outside_its_closed_set_is_a_bad_request(app):
    closed = [(path, body, at) for path, body, at, _ in fields() if at[-1] in CLOSED]
    assert {at[-1] for _, _, at in closed} == CLOSED
    assert bad(((path, at, word), app.post(path, with_(body, at, word)))
               for path, body, at in closed for word in ("someday", "Archive", "")) == []


@pytest.mark.parametrize("path", sorted(left_to_the_contract()))
def test_a_call_past_the_cap_is_too_large(app, path):
    """A command names each row a person chose, which may be all of a large folder: it may carry what a send may."""
    cap = (38 if path == "/api/command" else 1) << 20
    status, text = raw_post(app, path, headers={"Content-Length": str(cap + 1)})
    assert (status, json.loads(text)) == (413, problems.blank(413, "payload too large"))


# ── no JSON object ───────────────────────────────────────────────────────────────────────────────────────────────────

@pytest.mark.parametrize("body", [b"[1, 2]", b'"pk"', b"7", b"null", b"{not json"])
def test_a_json_body_that_isnt_an_object_is_a_bad_request(app, body):
    for path in ("/api/tasks/done", *sorted(left_to_the_contract())):
        r = app.post(path, body)
        assert (r.status, r.json) == (400, problems.BAD_REQUEST), path


def test_a_calls_values_in_a_list_are_no_object(app):
    """Its fields are named, never told by their order."""
    assert bad((path, app.post(path, list(body.values()))) for path, body in calls()) == []


def test_a_body_that_isnt_an_object_is_refused_by_the_guards_first(app):
    r = app.post("/api/command", b"[1, 2]", headers={"X-CSRF-Token": None})
    assert r.status == 403


def test_no_body_at_all_is_still_an_empty_object(app):
    assert app.post("/api/preferences", b"").status == 200

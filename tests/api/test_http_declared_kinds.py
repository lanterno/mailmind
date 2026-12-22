"""Every field api/openapi.json declares inside a POST's field, and every query parameter it declares, is read as the
kind the document says.

test_http_declared_fields.py holds the top-level fields of a POST's body to their kinds, and test_http_asked_names.py the
names inside a field and of a query string to the document; this holds what those leave: the kind of a list's items, of
an object's fields (`copies`' `key` and `uid`, `rows`' `whole`, a credential's `value`), and of each query parameter.
Within a request the route takes, each in turn holds a value of a kind its schema doesn't allow, and the answer must be
the bad request a field's reading gives; a query parameter that is text takes `x`, and one that is a number or a closed
set refuses it. A route, a field or a parameter added tomorrow is walked with no edit here."""
import urllib.parse

import pytest

import route_tables
from api.test_http_asked_names import GETS_LEFT_OUT, inside_given, named, query_for
from api.test_http_declared_fields import REFUSED_ANYWAY, bad_request, kinds, taken, walked, worded

ACCOUNTS = ("/api/accounts/add", "/api/accounts/edit")
COMPOSING = ("/api/send", "/api/draft")
# Fields inside a field that a use case reads, not the route: it refuses a wrong kind as it does a wrong value, in its
# own words (a `refused` problem), not the bad request a field's reading gives. An account's credential is judged by
# `credential::credential_from`, each of its fields beside the style that reads it (`BESIDE`); a file a composer sends by
# `attachments::decode`.
WORDED = {(path, f"credential.{name}") for path in ACCOUNTS for name in ("ref", "value", "var")} \
    | {(path, f"attachments.{name}") for path in COMPOSING for name in ("b64", "cid", "content_type", "filename")}
BESIDE = {"credential.value": {"style": "keychain"}, "credential.ref": {"style": "op"}, "credential.var": {"style": "env"}}
# What else a body needs for its credential to be judged: an account is added only to a host, which is judged first.
JUDGED_WITH = {"/api/accounts/add": {"host": "imap.example.test"}}
# A list whose items a use case judges, which refuses an item of another kind in its own words.
LISTED_WORDED = {(path, "attachments") for path in COMPOSING}
# What a good body gives a field whose use case judges what is in it, past what `inside_given` makes: a file it takes.
GOOD_INSIDE = {"attachments": [{"filename": "note.txt", "content_type": "text/plain", "b64": "aGk="}]}
# What a good body gives a field its route takes only whole, past the empty object `inside_given` makes: the copy a held
# list keeps in its place.
WHOLE_INSIDE = {"keep": {"key": 5, "folder": "INBOX", "uid": 5}}
# Fields inside a field whose kind the server doesn't refuse, with why. A credential's style: the document names its
# closed set, and any other value, of any kind, is no credential at all, which an edit reads as keeping the saved one.
# A draft account's endpoints and its credential, which the document leaves without a kind: what `/api/accounts/test`
# can't read is a failed test it answers, not a failed request. A preference a browser kept, left without a kind too: a
# value it can't be is left out of the import (`preferences::importable`).
HELD = {("/api/preferences/import", f"held.{name}")
        for name in route_tables.document()["components"]["schemas"]["HeldPreferences"]["properties"]["held"]["properties"]}
LOOSE = {(path, "credential.style") for path in ACCOUNTS} \
    | {("/api/accounts/test", f"draft.{name}") for name in ("credential", "host", "port", "smtp_host", "smtp_port", "type")} \
    | HELD


def good_body(world, path, schema):
    """A body the route takes, with a value in each field that names fields of its own (`inside_given`, `GOOD_INSIDE`)."""
    body = inside_given(schema, taken(world, path, schema))
    given = {**GOOD_INSIDE, **WHOLE_INSIDE}
    return {**body, **{name: value for name, value in given.items() if name in schema.get("properties", {})}}


def wrong_for(found):
    """A value of none of the kinds `found`: a number for what isn't one, else an object."""
    return {"a": 1} if found & {"integer", "number"} else 5


def item_of(given):
    """A body's value for a field whose schema names fields of its own, as one object to put a wrong kind in: the list's
    first item, or the object; and how to put it back."""
    listed = isinstance(given, list)
    one = (given[0] if given else None) if listed else given
    return (dict(one) if isinstance(one, dict) else {}), (lambda back: [back] if listed else back)


def inner_kinds(world):
    """Each field declared inside a POST's field, as (path, the good body, the outer name, the inner name, its kinds)."""
    for path, schema in walked():
        body = good_body(world, path, schema)
        for outer, field in schema.get("properties", {}).items():
            for inner, inner_schema in named(field).items():
                yield path, body, outer, inner, kinds(inner_schema)


def listed_kinds(world):
    """Each list field of a POST whose items are of one kind, as (path, the good body, its name, a wrong item)."""
    for path, schema in walked():
        body = good_body(world, path, schema)
        for name, field in schema.get("properties", {}).items():
            field = route_tables.resolved(field)
            for part in (field, *field.get("anyOf", [])):
                items = route_tables.resolved(part).get("items")
                if items is None:
                    continue
                found = {"object"} if named(items) else kinds(items)
                if found:
                    yield path, body, name, wrong_for(found)


# The walk posts every route once for each field it holds: a hundred requests and more.
@pytest.mark.timeout(900)
def test_every_field_declared_inside_a_field_is_read_as_the_kind_it_says(app, world, ai):
    unread, unreached, held = [], [], 0
    goods = {}
    for path, body, outer, inner, found in inner_kinds(world):
        name = f"{outer}.{inner}"
        if (path, name) in LOOSE:
            continue
        if found is None:
            unread.append((path, name, "has no kind in the document"))
            continue
        if path not in goods:
            goods[path] = app.post(route_tables.concrete(path), body)
        good = goods[path]
        if bad_request(good) != (path in REFUSED_ANYWAY):
            unreached.append((path, good.status, good.body))
            continue
        if path in REFUSED_ANYWAY:
            continue
        one, back = item_of(body.get(outer))
        wrong = wrong_for(found)
        if (path, name) in WORDED:
            given = {**body, **JUDGED_WITH.get(path, {}), outer: back({**one, **BESIDE.get(name, {}), inner: wrong})}
            r = app.post(route_tables.concrete(path), given)
            took = worded(r, good)
        else:
            r = app.post(route_tables.concrete(path), {**body, outer: back({**one, inner: wrong})})
            took = bad_request(r)
        if not took:
            unread.append((path, name, f"took {wrong!r}: {r.status} {r.body!r}"))
        held += 1
    app.settle(120)
    assert not unreached, unreached
    assert not unread, "\n".join(map(str, unread))
    assert held > 20


@pytest.mark.timeout(900)
def test_every_list_a_post_takes_refuses_an_item_of_another_kind(app, world, ai):
    unread, held = [], 0
    for path, body, name, wrong in listed_kinds(world):
        if path in REFUSED_ANYWAY:
            continue
        r = app.post(route_tables.concrete(path), {**body, name: [wrong]})
        if (path, name) in LISTED_WORDED:
            took = worded(r, app.post(route_tables.concrete(path), body))
        else:
            took = bad_request(r)
        if not took:
            unread.append((path, name, f"took [{wrong!r}]: {r.status} {r.body!r}"))
        held += 1
    app.settle(120)
    assert not unread, "\n".join(map(str, unread))
    assert held > 10


def query_parameters():
    """Each query parameter of a GET, as (path, its operation, its name, whether it is a number or a closed set)."""
    for method, path, operation in route_tables.every_route():
        if method != "GET" or not path.startswith("/api/") or path in GETS_LEFT_OUT:
            continue
        for parameter in operation.get("parameters", []):
            if parameter.get("in") == "query":
                found = kinds(parameter.get("schema", {})) or set()
                yield path, operation, parameter["name"], bool(found & {"integer", "number", "word"})


def test_every_query_parameter_is_read_as_the_kind_the_document_says(app, world):
    """A number or a closed set refuses `x` with the bad request a parameter's reading gives; text takes it, so a
    parameter the document says is text and the route reads as a number (`/api/search`'s `limit`, once) fails too."""
    unread, unreached, held = [], [], 0
    for path, operation, name, closed in query_parameters():
        given = dict(urllib.parse.parse_qsl(query_for(world, operation).removeprefix("?")))
        good = app.get(route_tables.concrete(path) + "?" + urllib.parse.urlencode(given))
        if bad_request(good):
            unreached.append((path, name, good.status, good.body))
            continue
        r = app.get(route_tables.concrete(path) + "?" + urllib.parse.urlencode({**given, name: "x"}))
        if bad_request(r) != closed:
            unread.append((path, name, f"took 'x': {r.status} {r.body!r}" if closed else "refused 'x'"))
        held += closed
    app.settle(60)
    assert not unreached, unreached
    assert not unread, "\n".join(map(str, unread))
    assert held > 15


def test_each_field_left_to_a_use_case_or_loose_is_one_the_document_declares_so():
    """An entry goes once the document no longer declares its field, or no longer leaves it loose."""
    declared = {(path, f"{outer}.{inner}"): kinds(inner_schema) for path, schema in walked()
                for outer, field in schema.get("properties", {}).items()
                for inner, inner_schema in named(field).items()}
    assert WORDED <= set(declared)
    assert set(BESIDE) <= {name for _, name in WORDED}
    assert set(JUDGED_WITH) <= set(ACCOUNTS)
    assert {outer for _, name in WORDED for outer in [name.split(".", 1)[0]]} >= set(GOOD_INSIDE)
    assert {(path, name.split(".", 1)[0]) for path, name in WORDED} >= LISTED_WORDED
    assert LOOSE <= set(declared)
    # A draft account's fields and a browser's preferences are left without a kind; a credential's style is a closed set
    # any other value misses.
    assert all(declared[(path, name)] is None for path, name in LOOSE if name.startswith(("draft.", "held.")))

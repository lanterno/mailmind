"""Every field api/openapi.json says a POST takes is one the server reads, as the kind the document says.

The document is kept by hand, and the server reads a body field by field (core/crates/mm-server/src/posted.rs), so
nothing else would notice a field the document offers the page and the server never reads, or reads as another kind.
This walks every POST route: within a body the route takes, each field in turn holds a value of a kind its schema
doesn't allow, and the answer must be the bad request a field's reading gives. A route added tomorrow, or a field added
to one, is walked with no edit here; what the walk can't hold is listed below with its reason, and a test fails when
an entry no longer applies."""
import pytest

import problems
import route_tables
from api.test_http_malformed_input import WALK_LEAVES_OUT, good_body

# What each route needs said, past `good_body`, to take the body at all.
ALSO = {"/api/move": {"to": "Archive"}, "/api/thread/move": {"to": "Archive"}, "/api/bulk/move": {"to": "Archive"},
        "/api/command/move": {"to": "Archive"},
        "/api/filters": {"verb": "create", "q": "from:lin@example.test", "id": None},
        "/api/views": {"verb": "create", "name": "Lin", "q": "from:lin@example.test", "id": None},
        "/api/snippets": {"verb": "save", "trigger": "hi", "text": "Hello"},
        "/api/ai/key": {"provider": "anthropic", "key": "sk-ant-test-0000"},
        "/api/sender/images": {"address": "lin@example.test"},
        # One permission at least: the document asks for neither by name.
        "/api/programs/allow": {"drafts": True},
        # An address no account has, refused only as its host is judged, last: what is wrong with a field before is
        # refused in its own words, and no account is added.
        "/api/accounts/add": {"email": "new@example.test", "credential": {"style": "proton_bridge"}}}
# Fields an account's use case reads, not the route: it refuses a wrong kind as it does a wrong value, in its own words
# (a `refused` problem saying what is wrong), not the bad request a field's reading gives.
WORDED = {(path, name) for path in ("/api/accounts/add", "/api/accounts/edit")
          for name in ("credential", "host", "port", "smtp_host", "smtp_port", "type")}
# Routes whose good body is itself the bad request, so a field's refusal shows nothing: a tidy's undo names a tidy the
# walk hasn't made.
REFUSED_ANYWAY = {"/api/tidy/undo"}
FITTING = (("string", "x"), ("integer", 1), ("number", 1), ("boolean", True), ("array", []), ("object", {}))


def kinds(schema):
    """The kinds of value a field's schema takes, null aside, or None when it says none. A closed set is `word`."""
    schema = route_tables.resolved(schema)
    if "anyOf" in schema:
        each = [kinds(member) for member in schema["anyOf"]]
        return None if None in each else set().union(*each)
    if "enum" in schema or "const" in schema:
        return {"word"}
    return {schema["type"]} - {"null"} if "type" in schema else None


def words(schema):
    """The words of a field that is a closed set, or of the closed set among what it takes."""
    schema = route_tables.resolved(schema)
    return [word for part in (schema, *schema.get("anyOf", [])) for word in route_tables.resolved(part).get("enum", [])]


def body_schema(operation):
    content = operation.get("requestBody", {}).get("content", {})
    return route_tables.resolved(content.get("application/json", {}).get("schema", {}))


def taken(world, path, schema):
    """A body the route takes: what it requires, as its kind; `good_body`; a closed set's own word; and `ALSO`."""
    fields = schema.get("properties", {})
    required = {name: next(value for kind, value in FITTING if kind in (kinds(fields[name]) or {"string"}) | {"object"})
                for name in schema.get("required", []) if not words(fields[name])}
    body = {**required, **good_body(world)}
    for name, field in fields.items():
        if words(field) and body.get(name) not in words(field):
            body[name] = words(field)[0]
    return {**body, **ALSO.get(path, {})}


def walked():
    """Every POST route the walk takes, as (path, its body's schema)."""
    return [(path, body_schema(operation)) for method, path, operation in route_tables.every_route()
            if method == "POST" and route_tables.concrete(path) not in WALK_LEAVES_OUT]


def bad_request(r):
    return (r.status, r.body) == (400, problems.BAD_REQUEST)


def worded(r, good):
    """A refusal in a use case's own words, which the body the route takes (`good`'s answer) wasn't given."""
    return r.status == 400 and isinstance(r.body, dict) and r.body.get("type") == "/problems/refused" \
        and (r.status, r.body) != (good.status, good.body)


# The walk posts every route once for each field it names: a few hundred requests.
@pytest.mark.timeout(900)
def test_every_field_the_document_declares_is_read_as_the_kind_it_says(app, world, ai):
    unread, unreached, held = [], [], 0
    for path, schema in walked():
        body = taken(world, path, schema)
        good = app.post(route_tables.concrete(path), body)
        refused_anyway = bad_request(good)
        if path == "/api/accounts/add" and good.status == 200:
            unreached.append((path, "added an account, so what comes next is refused as one that exists"))
            continue
        if refused_anyway != (path in REFUSED_ANYWAY):
            unreached.append((path, "is refused whatever it holds" if refused_anyway else "is in REFUSED_ANYWAY and is taken"))
            continue
        for name, field in schema.get("properties", {}).items():
            found = kinds(field)
            if found is None:
                unread.append((path, name, "has no kind in the document"))
            elif not refused_anyway:
                wrong = 5 if "object" in found else {"a": 1}
                r = app.post(route_tables.concrete(path), {**body, name: wrong})
                if not (worded(r, good) if (path, name) in WORDED else bad_request(r)):
                    unread.append((path, name, f"took {wrong!r}: {r.status} {r.body!r}"))
                held += 1
    app.settle(120)
    assert not unreached
    assert not unread
    assert held > 250      # the walk reads the fields it holds

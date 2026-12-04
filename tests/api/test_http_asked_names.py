"""Every name a route reads of a request is one api/openapi.json declares for it.

The document is kept by hand, and the server reads a request name by name (core/crates/mm-server/src/posted.rs, body.rs,
schema.rs and query.rs), so nothing else would notice a field a route reads that the document never offers the page:
the page's types wouldn't have it, and the Mac app's wouldn't either. The test launcher's build records each name a
route asks of a request's body or query string, given or not (core/crates/mm-server/src/asked.rs, the `asked` line of
support/served.py). This walks every route, each POST with a body it takes (test_http_declared_fields.py's) and each
GET with no query, and holds each name asked to the route's request schema, or its query parameters. A name read inside
a field's value (`draft.host`) is held to that field's schema. A route or a field added tomorrow is walked with no edit
here.

A name read only on a path the walk doesn't take goes unseen; what the walk does reach is most of what a route reads,
since a route reads its fields before it judges them."""
import urllib.parse

import pytest

import route_tables
import schema_document
from api.test_http_declared_fields import ALSO, body_schema, taken
from api.test_http_malformed_input import WALK_LEAVES_OUT
from fixtures import world as w

# The event stream goes on until the server stops.
GETS_LEFT_OUT = {"/api/events"}
# Names a route reads that its use case never uses, so the document rightly leaves them out: a send and a save share
# their reading (`composition` in core/crates/mm-server/src/routes/compose.rs), and a send has no use for a save's
# `delete`, `autosave` and `base_version`, nor a save for a send's `send_after`. Each is still refused as the wrong kind.
READ_FOR_NOTHING = {("POST", "/api/send", "body", "delete"), ("POST", "/api/send", "body", "autosave"),
                    ("POST", "/api/send", "body", "base_version"), ("POST", "/api/draft", "body", "send_after")}
# What a body gives, past test_http_declared_fields.py's, for the walk to reach the names read inside a field: a draft's
# fields are read whatever it holds, and an empty one is tried at no server.
INSIDE = {"/api/accounts/test": {"draft": {}}}
# A query parameter's value, by its name, where its kind alone wouldn't get the route past it.
GIVEN = {"account": w.ADA, "email": w.ADA, "addr": "lin@example.test", "q": "lin", "host": "imap.example.test",
         "part_id": "2", "group": "thread", "scope": "all", "lane": "all"}


def named(schema):
    """The fields a schema names, through `anyOf` and a list's items: {name: its schema}."""
    schema = route_tables.resolved(schema)
    found = {}
    for member in schema.get("anyOf", []):
        found.update(named(member))
    if "items" in schema:
        found.update(named(schema["items"]))
    found.update(schema.get("properties", {}))
    return found


def open_ended(schema):
    """Whether a schema takes fields it doesn't name: an object it says nothing of, or one that allows any more."""
    schema = route_tables.resolved(schema)
    if any(open_ended(member) for member in schema.get("anyOf", [])):
        return True
    if "items" in schema:
        return open_ended(schema["items"])
    if schema.get("type") not in (None, "object"):
        return False
    return not schema.get("properties") or schema.get("additionalProperties", False) not in (False,)


def declares(schema, name):
    """Whether `schema` declares the dotted `name`, each part a field of the one before."""
    for part in name.split("."):
        fields = named(schema)
        if part not in fields:
            return open_ended(schema)
        schema = fields[part]
    return True


def query_names(operation):
    return {p["name"] for p in operation.get("parameters", []) if p.get("in") == "query"}


def undeclared(asked):
    """Each name asked that the document doesn't declare for its route, as (method, route, where, name)."""
    found = []
    for method, path, part, name in sorted(asked):
        route, operation = schema_document.operation_for(method, path) or (path, None)
        if operation is None:
            found.append((method, route, part, name))
        elif part == "query" and name not in query_names(operation):
            found.append((method, route, part, name))
        elif part == "body" and not declares(body_schema(operation), name):
            found.append((method, route, part, name))
    return found


def query_for(world, operation):
    """A query string giving each parameter the operation declares: a stored copy's own key, folder and uid, a closed
    set's first word, `GIVEN`'s value, or one of the parameter's kind."""
    copy = world.copy("ada-inbox-05-receipt.eml")
    given = {}
    for parameter in operation.get("parameters", []):
        name, schema = parameter["name"], route_tables.resolved(parameter.get("schema", {}))
        if parameter.get("in") != "query":
            continue
        words = [word for part in (schema, *schema.get("anyOf", [])) for word in route_tables.resolved(part).get("enum", [])]
        given[name] = copy[name] if name in copy else words[0] if words else GIVEN.get(name, "1")
    return "?" + urllib.parse.urlencode(given) if given else ""


def get_every_route(app, world):
    """Each GET of the API, with no query, then with each parameter it declares."""
    for method, path, operation in route_tables.every_route():
        if method == "GET" and path.startswith("/api/") and path not in GETS_LEFT_OUT:
            app.get(route_tables.concrete(path))
            if operation.get("parameters"):
                app.get(route_tables.concrete(path) + query_for(world, operation))


def walk(app, world):
    """Every route: each POST with a body it takes, those that would undo the walk's world last, and each GET with no
    query and with its parameters. What each asked."""
    posts = [(path, schema) for method, path, operation in route_tables.every_route() if method == "POST"
             for schema in [body_schema(operation)]]
    posts.sort(key=lambda each: route_tables.concrete(each[0]) in WALK_LEAVES_OUT)
    for path, schema in posts:
        app.post(route_tables.concrete(path), {**taken(world, path, schema), **INSIDE.get(path, {})})
    get_every_route(app, world)
    app.settle(120)
    return app.asked()


@pytest.mark.timeout(600)
def test_every_name_a_route_reads_is_one_the_document_declares(app, world, ai):
    asked = walk(app, world)
    found = [one for one in undeclared(asked) if one not in READ_FOR_NOTHING]
    assert READ_FOR_NOTHING <= asked, "READ_FOR_NOTHING names what no route reads now"
    assert {name for _, path, _, name in asked if path in INSIDE and "." in name}, "INSIDE reaches no field's own"
    assert found == [], "names read that api/openapi.json doesn't declare:\n" + "\n".join(map(str, found))
    # The walk reads what it holds: every POST but the few that take no body asks a name of it, and every GET that
    # declares a parameter asks one of its query string.
    assert len({(m, p) for m, p, part, _ in asked if part == "body"}) > 60
    assert len({(m, p) for m, p, part, _ in asked if part == "query"}) > 20


def test_every_query_parameter_the_document_declares_is_one_its_route_reads(app, world):
    """The other way: a parameter the document offers that its route never reads is one the page sends for nothing."""
    get_every_route(app, world)
    app.settle(60)
    read = {(m, schema_document.operation_for(m, p)[0], name) for m, p, part, name in app.asked() if part == "query"}
    unread = [(method, path, name) for method, path, operation in route_tables.every_route()
              if method == "GET" and path.startswith("/api/") and path not in GETS_LEFT_OUT
              for name in sorted(query_names(operation)) if (method, path, name) not in read]
    assert unread == [], "query parameters api/openapi.json declares that no route read:\n" + "\n".join(map(str, unread))


def test_also_names_only_routes_there_are():
    assert set(ALSO) <= {path for _, path, _ in route_tables.every_route()}

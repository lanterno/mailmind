"""Every name a route reads of a request is one api/openapi.json declares for it.

The document is kept by hand, and the server reads a request name by name (core/crates/mm-server/src/posted.rs, body.rs,
schema.rs and query.rs), so nothing else would notice a field a route reads that the document never offers the page:
the page's types wouldn't have it, and the Mac app's wouldn't either. The test launcher's build records each name a
route asks of a request's body or query string, given or not (core/crates/mm-server/src/asked.rs, the `asked` line of
support/served.py). This walks every route, each POST with a body it takes (test_http_declared_fields.py's) and each
GET with no query, and holds each name asked to the route's request schema, or its query parameters. A name read inside
a field's value (`draft.host`, `copies.key`) is held to that field's schema, and each name the document declares inside
a field is held the other way, to be one its route reads: the walk gives every such field a value. A value a use case
judges itself (a composer's `attachments` and `resume`) is handed on with only the names its route picked out of it
(`Fields::picked`), so those are asked too; an account's `credential` is handed on whole (`READ_BY_A_USE_CASE`). A route
or a field added tomorrow is walked with no edit here.

A name read only on a path the walk doesn't take goes unseen; what the walk does reach is most of what a route reads,
since a route reads its fields before it judges them."""
import urllib.parse

import pytest

import route_tables
import schema_document
from api.test_http_declared_fields import ALSO, FITTING, body_schema, taken, words
from api.test_http_malformed_input import WALK_LEAVES_OUT
from fixtures import world as w

# The event stream goes on until the server stops.
GETS_LEFT_OUT = {"/api/events"}
# Names the document declares inside a field that a use case reads, not its route: the route hands the value on whole,
# to be judged in the use case's own words (`credential::credential_from`), so none of them is recorded as asked. A
# credential isn't picked as a composer's files are: a webmail person's edit is refused for one that says anything at
# all (`Directory::update_account`), a name no style reads included. test_http_declared_kinds.py holds that each is read.
READ_BY_A_USE_CASE = {(path, f"credential.{name}") for path in ("/api/accounts/add", "/api/accounts/edit")
                      for name in ("ref", "style", "value", "var")}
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


def example(schema):
    """A value of a schema's kind: its first kind that isn't null, a closed set's first word, an object with a value for
    each field it names, a list of one item."""
    schema = route_tables.resolved(schema)
    members = [m for m in schema.get("anyOf", []) if route_tables.resolved(m).get("type") != "null"]
    if members:
        return example(members[0])
    if words(schema):
        return words(schema)[0]
    if "properties" in schema:
        return {name: example(field) for name, field in schema["properties"].items()}
    if "items" in schema:
        return [example(schema["items"])]
    return dict(FITTING).get(schema.get("type"), "x")


def listed_items(schema):
    """The schema of a list field's items, through `anyOf`; None for a field that is no list."""
    schema = route_tables.resolved(schema)
    for part in (schema, *schema.get("anyOf", [])):
        if "items" in route_tables.resolved(part):
            return route_tables.resolved(part)["items"]
    return None


def inside_given(schema, body):
    """`body`, with a value for each field of `schema` that names fields of its own and that the body leaves empty, so its
    route reads what is in it: a list of one item with each of its fields, or else an empty object, whose names a route
    asks whether they are given or not (a whole account draft would be tried at its host)."""
    given = dict(body)
    for name, field in schema.get("properties", {}).items():
        if not given.get(name) and named(field):
            items = listed_items(field)
            given[name] = [example(items)] if items is not None else {}
    return given


def declared_inside(schema, outer=""):
    """Each name the document declares inside a field of `schema`, dotted as a name asked inside a field is."""
    for name, field in named(schema).items():
        for inner in named(field):
            yield f"{outer}{name}.{inner}"
        yield from declared_inside(field, f"{outer}{name}.")


def unread_inside(asked):
    """Each name declared inside a field of a POST's body that its route never asked, as (route, name), and the names a
    use case reads (`READ_BY_A_USE_CASE`) that are declared and unasked."""
    read = {(schema_document.operation_for(m, p)[0], name) for m, p, part, name in asked if part == "body"}
    unread = {(path, name) for method, path, operation in route_tables.every_route() if method == "POST"
              for name in declared_inside(body_schema(operation)) if (path, name) not in read}
    return sorted(unread - READ_BY_A_USE_CASE), unread & READ_BY_A_USE_CASE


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
        app.post(route_tables.concrete(path), inside_given(schema, taken(world, path, schema)))
    get_every_route(app, world)
    app.settle(120)
    return app.asked()


@pytest.mark.timeout(600)
def test_every_name_a_route_reads_is_one_the_document_declares(app, world, ai):
    asked = walk(app, world)
    found = undeclared(asked)
    assert found == [], "names read that api/openapi.json doesn't declare:\n" + "\n".join(map(str, found))
    unread, left_to_a_use_case = unread_inside(asked)
    assert unread == [], "names api/openapi.json declares inside a field that no route read:\n" + "\n".join(map(str, unread))
    # An entry goes once its route reads the name, or the document no longer declares it.
    assert left_to_a_use_case == READ_BY_A_USE_CASE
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

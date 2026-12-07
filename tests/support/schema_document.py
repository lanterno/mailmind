"""The API's schema document, api/openapi.json, held to what the server really answers.

The document is kept by hand, and the page's types and the Mac app's are written from it, so nothing else would notice it
going wrong: each JSON answer of a route the served suites ask must fit the schema the document gives that route's
status, with no field the schema doesn't name. `Served` looks at every answer it gets (`note`), what doesn't fit goes
in `violations`, and the fixture that started the server fails the test as it ends (`verify`).

With SCHEMA_DOCUMENT_ANSWERED naming a folder, each JSON answer is also written down there as `METHOD route status`, a
file for each process, so a run of the suites can say which of the document's answers no test receives (`answered`).
It isn't a MAILMIND_ variable, which tests/conftest.py clears before any test runs.

The document's schemas use a small set of JSON Schema's words (`WORDS`), which `faults` reads itself; one that uses
another fails loudly, so a word is never quietly ignored.
"""
import json
import os
import re

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
DOCUMENT = os.path.join(ROOT, "api", "openapi.json")
JSON_TYPES = ("application/json", "application/problem+json")
# What a schema may say. `title`, `description` and `default` say nothing of a value.
WORDS = {"$ref", "additionalProperties", "anyOf", "const", "default", "description", "enum", "items", "maxItems",
         "properties", "required", "title", "type"}
METHODS = ("get", "post", "put", "patch", "delete", "head")

HOLDING = True      # off for a test that asks for an answer the document doesn't say on purpose
violations = []
_document = None
_routes = None


def document():
    global _document
    if _document is None:
        with open(DOCUMENT, encoding="utf-8") as f:
            _document = json.load(f)
    return _document


def operations(fronts=False):
    """Every operation an App serves that the document names, as (METHOD, path, operation), in the document's order: not
    a webmail install's front's own (`x-front`), which no App answers, unless `fronts` asks for those too."""
    return [(method.upper(), path, operation)
            for path, item in document()["paths"].items() for method, operation in item.items()
            if method in METHODS and (fronts or not operation.get("x-front"))]


def _pattern(path):
    """A path of the document as a pattern: `{name}` is one segment, but a last one takes the rest, as the server's does."""
    parts = re.split(r"(\{[^}]+\})", path)
    out = "".join(("(.+)" if i == len(parts) - 2 and parts[-1] == "" else "([^/]+)") if part.startswith("{") else re.escape(part)
                  for i, part in enumerate(parts))
    return re.compile(out + r"\Z")


def operation_for(method, path):
    """The operation that answers this request, or None. `path` is as sent, with or without a query. A webmail install's
    front's own (`x-front`, its admin routes and its sign-in's) are among them: their answers are held too."""
    global _routes
    if _routes is None:
        _routes = [(m, _pattern(p), p, op) for m, p, op in operations(fronts=True)]
    path = path.split("?", 1)[0]
    literal = [(p, op) for m, _, p, op in _routes if m == method and p == path]
    if literal:
        return literal[0]
    for m, pattern, p, op in _routes:
        if m == method and "{" in p and pattern.match(path):
            return p, op
    return None


def _resolved(schema):
    while "$ref" in schema:
        name = schema["$ref"].rsplit("/", 1)[-1]
        schema = document()["components"]["schemas"][name]
    return schema


def _is(kind, value):
    if kind == "null":
        return value is None
    if kind == "boolean":
        return isinstance(value, bool)
    if kind == "integer":
        return isinstance(value, int) and not isinstance(value, bool)
    if kind == "number":
        return isinstance(value, (int, float)) and not isinstance(value, bool)
    if kind == "string":
        return isinstance(value, str)
    if kind == "array":
        return isinstance(value, list)
    if kind == "object":
        return isinstance(value, dict)
    raise AssertionError(f"api/openapi.json names a type this check doesn't read: {kind!r}")


def faults(schema, value, where="$"):
    """What is wrong with `value` as `schema` says it, each as a line naming where; nothing when it fits."""
    schema = _resolved(schema)
    unread = set(schema) - WORDS
    assert not unread, f"api/openapi.json uses {sorted(unread)} at {where}, which this check doesn't read"
    if "anyOf" in schema:
        each = [faults(member, value, where) for member in schema["anyOf"]]
        if all(each):
            closest = min(each, key=len)
            return [f"{where}: fits none of its {len(each)} shapes; the closest says: {'; '.join(closest[:3])}"]
        return []
    found = []
    if "const" in schema and value != schema["const"]:
        return [f"{where}: {value!r} isn't {schema['const']!r}"]
    if "enum" in schema and value not in schema["enum"]:
        return [f"{where}: {value!r} isn't one of {schema['enum']!r}"]
    kind = schema.get("type")
    if isinstance(kind, str) and not _is(kind, value):
        return [f"{where}: {type(value).__name__} where the document says {kind}"]
    if isinstance(value, dict):
        named = schema.get("properties", {})
        for name in schema.get("required", []):
            if name not in value:
                found.append(f"{where}: no {name!r}, which the document requires")
        extra = schema.get("additionalProperties", True)
        for name, held in value.items():
            if name in named:
                found += faults(named[name], held, f"{where}.{name}")
            elif extra is False:
                found.append(f"{where}: {name!r}, which the document doesn't name")
            elif isinstance(extra, dict):
                found += faults(extra, held, f"{where}.{name}")
    if isinstance(value, list):
        if "maxItems" in schema and len(value) > schema["maxItems"]:
            found.append(f"{where}: {len(value)} items, over the document's {schema['maxItems']}")
        if "items" in schema:
            for i, item in enumerate(value):
                found += faults(schema["items"], item, f"{where}[{i}]")
    return found


def fault_in(method, path, status, content_type, body):
    """What's wrong with a route's answer as the document says it, or None. An answer that isn't JSON is held to nothing,
    as the document says of a file, a document or a stream; nor is a path the document doesn't name, which the tests of
    the perimeter ask on purpose."""
    if not content_type.split(";")[0].strip().lower() in JSON_TYPES:
        return None
    found = operation_for(method, path)
    if found is None:
        return None
    route, operation = found
    declared = operation.get("responses", {}).get(str(status))
    try:
        answer = json.loads(body)
    except ValueError:
        return f"{method} {route} answered {status} as JSON that doesn't parse"
    if declared is None:
        return f"{method} {route} answered {status}, which api/openapi.json doesn't declare: {answer!r}"
    schemas = [c["schema"] for kind, c in declared.get("content", {}).items() if kind in JSON_TYPES]
    if not schemas:
        return f"{method} {route} answered {status} with JSON, which api/openapi.json says isn't JSON: {answer!r}"
    wrong = faults(schemas[0], answer)
    if wrong:
        return f"{method} {route} answered {status} with what api/openapi.json doesn't say: " + "; ".join(wrong[:5])
    return None


def _write_down(method, path, status, content_type):
    folder = os.environ.get("SCHEMA_DOCUMENT_ANSWERED")
    if not folder or content_type.split(";")[0].strip().lower() not in JSON_TYPES:
        return
    found = operation_for(method, path)
    if found is not None:
        with open(os.path.join(folder, f"answered-{os.getpid()}.txt"), "a", encoding="utf-8") as f:
            f.write(f"{method} {found[0]} {status}\n")


def answered(folder):
    """What a run that wrote its answers down in `folder` received: {(METHOD, route, status)}."""
    seen = set()
    for name in os.listdir(folder):
        if name.startswith("answered-"):
            with open(os.path.join(folder, name), encoding="utf-8") as f:
                seen |= {(m, r, int(s)) for m, r, s in (line.split() for line in f if line.strip())}
    return seen


def note(method, path, status, content_type, body):
    """Look at one answer the server gave."""
    _write_down(method, path, status, content_type or "")
    if not HOLDING:
        return
    fault = fault_in(method, path, status, content_type or "", body)
    if fault:
        violations.append(fault)


def verify():
    """Fail the test that's ending if the document wasn't true of an answer, and start the next afresh."""
    found = [*violations]
    violations.clear()
    assert not found, "\n".join(found)

"""Every route the server has, read from the API's own document (api/openapi.json). What walks the routes asks here, so a
route added tomorrow is walked, with no edit to the test."""
import functools
import json
import os
import re

DOCUMENT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "api", "openapi.json")
METHODS = ("get", "post", "put", "patch", "delete", "head", "options")


@functools.cache
def document():
    with open(DOCUMENT, encoding="utf-8") as f:
        return json.load(f)


def every_route():
    """Every route an App serves, as (method, its path as the document writes it, its operation): not a webmail install's
    front's own (`x-front`), which no App answers."""
    return [(method.upper(), path, operation)
            for path, item in document()["paths"].items()
            for method, operation in item.items() if method in METHODS and not operation.get("x-front")]


def front_routes():
    """A webmail install's front's own routes (`x-front`): the sign-in, its way back and the sign-out, which it answers
    before any person's App, as (method, path, operation)."""
    return [(method.upper(), path, operation)
            for path, item in document()["paths"].items()
            for method, operation in item.items() if method in METHODS and operation.get("x-front")]


def concrete(path, value=1):
    """A path a route answers, with `value` for each of its parameters."""
    return re.sub(r"\{[^}]*\}", str(value), path)


def paths(value=1):
    """Every route, as (method, a path it answers)."""
    return {(method, concrete(path, value)) for method, path, _ in every_route()}


def resolved(schema):
    """A schema, with a `$ref` into the document's components followed to what it names."""
    while "$ref" in schema:
        at = document()
        for part in schema["$ref"].removeprefix("#/").split("/"):
            at = at[part]
        schema = at
    return schema


def posted_fields():
    """Every POST route, as {a path it answers: the fields its body's schema names}: what the page may send each. A route
    that reads no body names none."""
    fields = {}
    for method, path, operation in every_route():
        if method == "POST":
            content = operation.get("requestBody", {}).get("content", {})
            schema = resolved(content.get("application/json", {}).get("schema", {}))
            fields[concrete(path)] = sorted(schema.get("properties", {}))
    return fields

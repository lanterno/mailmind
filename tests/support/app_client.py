"""A client that talks to a MailMind server on loopback the way the page does: same-origin, with a CSRF token on every
request. support/served.py builds the server a suite starts on it, with the token that server's page carries.
"""
import http.client
import json
from dataclasses import dataclass

import canaries
import schema_document

CSRF = "test-csrf-token"


@dataclass
class Response:
    status: int
    headers: dict
    body: object            # parsed JSON, or bytes for anything else

    @property
    def json(self):
        assert isinstance(self.body, (dict, list)), f"not JSON: {self.headers.get('content-type')}"
        return self.body


class AppClient:
    def __init__(self, port):
        self.port = port
        self.origin = f"http://127.0.0.1:{port}"

    def request(self, method, path, body=None, headers=None):
        h = {"Host": f"127.0.0.1:{self.port}", "Sec-Fetch-Site": "same-origin", "X-CSRF-Token": CSRF}
        data = None
        if method == "POST":
            h["Origin"] = self.origin
            h["Content-Type"] = "application/json"
            data = body if isinstance(body, bytes) else json.dumps(body if body is not None else {}).encode()
        for k, v in (headers or {}).items():
            if v is None:
                h.pop(k, None)
            else:
                h[k] = v
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
        try:
            conn.request(method, path, body=data, headers=h)
            r = conn.getresponse()
            payload = r.read()
            hdrs = {k.lower(): v for k, v in r.getheaders()}
        finally:
            conn.close()
        canaries.answer(method, path, r.status, payload)
        if payload:                             # a HEAD has none
            schema_document.note(method, path, r.status, hdrs.get("content-type"), payload)
        parsed = payload
        if payload and hdrs.get("content-type", "").startswith(("application/json", "application/problem+json")):   # a HEAD has none
            parsed = json.loads(payload)
        return Response(r.status, hdrs, parsed)

    def get(self, path, **kw):
        return self.request("GET", path, **kw)

    def post(self, path, body=None, **kw):
        return self.request("POST", path, body, **kw)

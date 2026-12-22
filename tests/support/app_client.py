"""A client that talks to a MailMind server on loopback the way the page does: same-origin, with a CSRF token on every
request. support/served.py builds the server a suite starts on it, with the token that server's page carries.

It keeps the cookies the server sets, as a browser would, and sends them back: a webmail install's session among them.
`sign_in` signs a person in through the install's provider (the suites' fake, fakes/oidc_server.py), as a browser
does, and keeps that session's cookie and the CSRF token its page carries; `sign_out` ends it. What it asks of mail,
the commands and the lists held as views, is `Contract`'s (contract.py).
"""
import http.client
import json
import re
from dataclasses import dataclass
from urllib.parse import urlsplit

import canaries
import schema_document
from contract import Contract

CSRF = "test-csrf-token"
CSRF_META = re.compile(r'<meta name="csrf" content="([^"]+)"')
# What a browser sends with a top-level navigation it started itself, a typed URL's.
NAVIGATION = {"Sec-Fetch-Site": "none", "Sec-Fetch-Mode": "navigate", "Sec-Fetch-Dest": "document"}


@dataclass
class Response:
    status: int
    headers: dict
    body: object            # parsed JSON, or bytes for anything else

    @property
    def json(self):
        assert isinstance(self.body, (dict, list)), f"not JSON: {self.headers.get('content-type')}"
        return self.body


class AppClient(Contract):
    def __init__(self, port):
        self.port = port
        self.origin = f"http://127.0.0.1:{port}"
        self.csrf = CSRF
        self.cookies = {}

    def cookie_header(self):
        """The cookies kept, as a request's Cookie header carries them; None when there are none."""
        return "; ".join(f"{name}={value}" for name, value in self.cookies.items()) or None

    def _keep(self, set_cookies):
        """Each Set-Cookie line kept, or let go: a cookie set with Max-Age=0 or no value is cleared."""
        for line in set_cookies:
            pair, *attributes = [part.strip() for part in line.split(";")]
            name, _, value = pair.partition("=")
            cleared = any(a.lower().replace(" ", "") == "max-age=0" for a in attributes)
            if cleared or not value:
                self.cookies.pop(name, None)
            else:
                self.cookies[name] = value

    def request(self, method, path, body=None, headers=None):
        h = {"Host": f"127.0.0.1:{self.port}", "Sec-Fetch-Site": "same-origin", "X-CSRF-Token": self.csrf,
             "Cookie": self.cookie_header()}
        data = None
        if method == "POST":
            h["Origin"] = self.origin
            h["Content-Type"] = "application/json"
            data = body if isinstance(body, bytes) else json.dumps(body if body is not None else {}).encode()
        for k, v in (headers or {}).items():
            h[k] = v
        h = {k: v for k, v in h.items() if v is not None}
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
        try:
            conn.request(method, path, body=data, headers=h)
            r = conn.getresponse()
            payload = r.read()
            hdrs = {k.lower(): v for k, v in r.getheaders()}
            self._keep(r.msg.get_all("Set-Cookie") or [])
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

    def navigate(self, path):
        """A top-level navigation to `path`, as a browser makes one from a typed URL: no CSRF token, the cookies kept."""
        return self.get(path, headers={"X-CSRF-Token": None, **NAVIGATION})

    def sign_in(self, provider, email, password=None, next_path=None):
        """`email` signed in through `provider` (a fakes.oidc_server.FakeOIDC) as a browser signs in: /auth/login, the
        provider's sign-in (its headless /api/auth, as its /login page's script asks it), and the way back, carrying
        the sign-in's cookie. The session's cookie is kept, and the CSRF token its page carries becomes this client's.
        Returns the way back's answer; with `password` wrong, the provider's refusal, and nobody is signed in."""
        login = self.navigate("/auth/login" + (f"?next={next_path}" if next_path else ""))
        assert login.status == 302, f"/auth/login answered {login.status}"
        authorize = urlsplit(login.headers["location"])
        assert f"{authorize.scheme}://{authorize.netloc}" == provider.issuer, "the sign-in went elsewhere"
        if password is None:
            password = provider.people[email].password
        status, said = provider_auth(provider, email, password, authorize.query)
        if status != 200:
            return Response(status, {}, said)
        back = urlsplit(said["location"])
        assert f"{back.scheme}://{back.netloc}" == self.origin, f"the provider sent the sign-in back elsewhere: {back}"
        # The browser comes back from the provider's page, by a navigation from its name: another port of this host.
        returned = self.get(f"{back.path}?{back.query}", headers={"X-CSRF-Token": None, **NAVIGATION,
                                                                    "Sec-Fetch-Site": "same-site"})
        if returned.status in (200, 303):
            self.csrf = self.page_token()
        return returned

    def page_token(self):
        """The CSRF token the page at / carries for this client's session."""
        page = self.navigate("/")
        found = CSRF_META.search(page.body.decode("utf-8", "replace")) if isinstance(page.body, bytes) else None
        if found is None:
            raise AssertionError(f"the page at / carries no CSRF token (status {page.status})")
        return found.group(1)

    def sign_out(self):
        """POST /auth/logout with the session's token: its answer, which sends the browser on to the provider's own
        sign-out. The cookie it clears is let go."""
        return self.post("/auth/logout")


def provider_auth(provider, email, password, query):
    """Stalwart's headless sign-in, POST /api/auth with `authCode`, for the authorization request `query`: its status
    and parsed answer."""
    conn = http.client.HTTPConnection("127.0.0.1", provider.port, timeout=30)
    try:
        body = json.dumps({"type": "authCode", "accountName": email, "accountSecret": password, "query": query})
        conn.request("POST", "/api/auth", body=body.encode(), headers={"Content-Type": "application/json",
                                                                      "Accept": "application/json"})
        r = conn.getresponse()
        return r.status, json.loads(r.read() or b"{}")
    finally:
        conn.close()


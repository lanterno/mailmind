"""A stand-in for Stalwart's OpenID provider on a loopback port: what a webmail install signs people in through
(core/crates/mm-stalwart's `oidc`, behind mm-server's front), shaped as Stalwart 1.2.3 answers.

Its issuer is its own origin, `http://127.0.0.1:<port>` (`issuer`), which the server takes as MAILMIND_SIGN_IN_ISSUER and
its back channel alike. It answers:
- GET /.well-known/openid-configuration: discovery, every endpoint on the issuer's origin, as Stalwart's names them;
- GET /login?<the authorization request>: a sign-in form (no script), whose POST /login answers 303 to where the
  sign-in goes back to; and POST /api/auth, Stalwart's headless shape the /login page's script uses:
  `{"type": "authCode", "accountName", "accountSecret", "query"}` answers `{"type": "authenticated", "location"}`, or a
  401 for a wrong name or password, or an account disabled or deleted;
- POST /auth/token: `authorization_code` (client_secret_post, the redirect URI, PKCE S256, each code once) answers an
  opaque access token, a refresh token and an ES256 ID token; `refresh_token` answers a new access token and a new
  refresh token, the old one no longer good (rotating), and no ID token. A code, refresh token or account that is no
  longer good is `invalid_grant`; a wrong client or secret `invalid_client` (401);
- GET /auth/userinfo with the access token as a bearer: who it was given to, 403 for an account disabled, 401 for one
  deleted or a token unknown or expired;
- GET /auth/jwks.json: its one P-256 key, `kid` "default";
- GET /auth/logout: back to `post_logout_redirect_uri`;
- POST /jmap/ with the install's read-only API key (API_KEY) as a bearer: Stalwart's directory, as
  mm-stalwart's `directory` lists it, `x:Account/query` a page at a time and `x:Account/get` of that page's ids, each
  person a `User` with their roles (`{"@type": "User"}`, or the built-in Admin role's `{"@type": "Admin"}`), their own
  permissions (`authenticate` taken away while they are disabled), the bytes their mail takes and their quota. An
  account deleted is left out. Any other key is refused (401).

The client registered is CLIENT, with SECRET and the one redirect URI `redirect` names. Where a sign-in goes back to is
that URI; with `back_to` set (`send_back_to`), its origin is swapped for that one, as a name resolving to this machine
through the install's proxy would take a browser there: the suites reach the server on loopback, by no public name.

People: ada@ and bob@example.test (PEOPLE), with numeric subjects as Stalwart's are. ID tokens carry the times of
`now()`, the served program's frozen clock. The control API, for a test: `disable` and `enable` an account, `delete` it,
`expire_tokens` (every access and refresh token handed out so far, or one person's), `expire_access` (the access
tokens alone), `change_email` (a subject that comes back with another address), `make_admin` (the built-in Admin
role given) and `permit` (permissions of their own, the role left as it was). `holder` says whose mailbox an
access token opens, which the fake IMAP and SMTP servers take token logins by. `requests` keeps each request's method and path, in order.
"""
import base64
import hashlib
import html
import json
import secrets
import socket
import threading
from dataclasses import dataclass, field
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qsl, urlencode, urlsplit, urlunsplit

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature

CLIENT = "mailmind-webmail"
SECRET = "oauth-client-secret-for-tests"            # fictional; the fake takes this one and no other
KID = "default"
# How long an access token and an ID token last, in seconds, as Stalwart's defaults have them.
ACCESS_SECONDS = 3600
ID_SECONDS = 900
SCOPE = "openid offline_access urn:ietf:params:oauth:scope:mail"
API_KEY = "stalwart-api-key-for-tests"              # fictional; the read-only API key the directory is listed with
# Stalwart's alphabet for an account's id: the number its subject is, five bits a letter, the most significant first.
ID_ALPHABET = "abcdefghijklmnopqrstuvwxyz792013"


@dataclass
class Person:
    sub: str
    email: str
    name: str
    password: str
    disabled: bool = False
    deleted: bool = False
    roles: dict = field(default_factory=lambda: {"@type": "User"})
    permissions: dict = field(default_factory=lambda: {"@type": "Inherit"})
    used: int = 0
    quota: int | None = None


PEOPLE = {
    "ada@example.test": Person("2", "ada@example.test", "Ada Test", "ada-password-for-tests"),
    "bob@example.test": Person("4", "bob@example.test", "Bob Test", "bob-password-for-tests"),
}


def account_id(sub):
    """The id Stalwart names the account whose subject is `sub` by."""
    number, letters = int(sub), ""
    while True:
        letters = ID_ALPHABET[number % 32] + letters
        number //= 32
        if number == 0:
            return letters


def b64url(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def _utc_now():
    return datetime.now(timezone.utc)


class FakeOIDC:
    """The provider, started with `start` (or as a context manager) and stopped with `stop`."""

    CLIENT = CLIENT
    SECRET = SECRET
    API_KEY = API_KEY

    def __init__(self, redirect="https://webmail.example.test/auth/callback", now=_utc_now):
        self.redirect = redirect
        self.now = now
        self.back_to = None
        self.requests = []
        self.people = {email: Person(**vars(p)) for email, p in PEOPLE.items()}
        self._key = ec.generate_private_key(ec.SECP256R1())
        self._codes = {}            # code -> (sub, nonce, challenge, redirect)
        self._access = {}           # token -> sub
        self._refresh = {}          # token -> sub
        self._lock = threading.Lock()
        fake = self

        class Handler(BaseHTTPRequestHandler):
            def _read(self):
                return self.rfile.read(int(self.headers.get("content-length") or 0))

            def _send(self, status, body=b"", kind="application/json", headers=None):
                data = body if isinstance(body, bytes) else json.dumps(body).encode()
                self.send_response(status)
                for name, value in (headers or {}).items():
                    self.send_header(name, value)
                if data:
                    self.send_header("content-type", kind)
                self.send_header("content-length", str(len(data)))
                self.send_header("cache-control", "no-store")
                self.end_headers()
                self.wfile.write(data)

            def do_GET(self):
                fake._note("GET", self.path)
                fake._get(self)

            def do_POST(self):
                fake._note("POST", self.path)
                fake._post(self, self._read())

            def log_message(self, format, *args):
                pass

        class Server(ThreadingHTTPServer):
            daemon_threads = True
            address_family = socket.AF_INET

        self.httpd = Server(("127.0.0.1", 0), Handler)
        self.port = self.httpd.server_port
        self.issuer = f"http://127.0.0.1:{self.port}"
        self._thread = threading.Thread(target=self.httpd.serve_forever, kwargs={"poll_interval": 0.05},
                                        name="fake-oidc", daemon=True)

    # The control API.

    def send_back_to(self, origin):
        """Send each sign-in back to `origin` (the served program's, `http://127.0.0.1:<port>`) in place of the redirect
        URI's, its path and query kept."""
        self.back_to = origin

    def disable(self, email):
        self.people[email].disabled = True

    def enable(self, email):
        self.people[email].disabled = False

    def delete(self, email):
        """The account gone: its sign-in, its tokens and its userinfo with it."""
        self.people[email].deleted = True

    def expire_tokens(self, email=None):
        """Every access and refresh token handed out so far no longer good, or only those of `email`'s account."""
        sub = None if email is None else self.people[email].sub
        with self._lock:
            for held in (self._access, self._refresh):
                for token in [t for t, s in held.items() if sub is None or s == sub]:
                    del held[token]

    def expire_access(self, email=None):
        """Every access token handed out so far no longer good, or only those of `email`'s account; the refresh tokens
        stay good, as when an access token's hour is up."""
        sub = None if email is None else self.people[email].sub
        with self._lock:
            for token in [t for t, s in self._access.items() if sub is None or s == sub]:
                del self._access[token]

    def holder(self, token):
        """Whose mailbox an access token opens: the address of the account it was given to, or None for a token
        unknown or expired, or an account disabled or deleted. The fake IMAP and SMTP servers take token logins by it
        (their `tokens`), as Stalwart's own mail servers take its tokens."""
        with self._lock:
            sub = self._access.get(token)
        person = None if sub is None else self._person(sub)
        if person is None or person.disabled or person.deleted:
            return None
        return person.email

    def change_email(self, sub, email):
        """The account with subject `sub` now has the address `email`: its next ID token and userinfo say so."""
        person = next(p for p in self.people.values() if p.sub == sub)
        del self.people[person.email]
        person.email = email
        self.people[email] = person

    def make_admin(self, email):
        """Give `email`'s account Stalwart's built-in Admin role."""
        self.people[email].roles = {"@type": "Admin"}

    def permit(self, email, permissions):
        """Give `email`'s account `permissions` of its own (`{"sysAccountGet": True}`), its role left as it was."""
        self.people[email].permissions = {"@type": "Merge", "enabledPermissions": dict(permissions)}

    def paths(self, method=None):
        """The paths asked, without their queries, in order: of `method`'s requests alone if it is given."""
        return [path.split("?")[0] for m, path in self.requests if method in (None, m)]

    # What it answers.

    def _note(self, method, path):
        with self._lock:
            self.requests.append((method, path))

    def discovery(self):
        at = self.issuer
        return {
            "issuer": at,
            "authorization_endpoint": f"{at}/login",
            "token_endpoint": f"{at}/auth/token",
            "userinfo_endpoint": f"{at}/auth/userinfo",
            "jwks_uri": f"{at}/auth/jwks.json",
            "registration_endpoint": f"{at}/auth/register",
            "device_authorization_endpoint": f"{at}/auth/device",
            "revocation_endpoint": f"{at}/auth/revoke",
            "end_session_endpoint": f"{at}/auth/logout",
            "scopes_supported": ["openid", "offline_access", "urn:ietf:params:oauth:scope:mail"],
            "response_types_supported": ["code"],
            "subject_types_supported": ["public"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "token_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
            "id_token_signing_alg_values_supported": ["ES256"],
            "claims_supported": ["sub", "name", "preferred_username", "email", "email_verified"],
            "code_challenge_methods_supported": ["S256"],
            "authorization_response_iss_parameter_supported": True,
        }

    def jwks(self):
        numbers = self._key.public_key().public_numbers()
        return {"keys": [{"kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256", "kid": KID,
                          "x": b64url(numbers.x.to_bytes(32, "big")), "y": b64url(numbers.y.to_bytes(32, "big"))}]}

    def _get(self, h):
        parts = urlsplit(h.path)
        query = dict(parse_qsl(parts.query))
        if parts.path == "/.well-known/openid-configuration":
            return h._send(200, self.discovery())
        if parts.path == "/auth/jwks.json":
            return h._send(200, self.jwks())
        if parts.path == "/login":
            return h._send(200, self._form(parts.query).encode(), "text/html; charset=utf-8")
        if parts.path == "/auth/userinfo":
            return h._send(*self._userinfo(h.headers.get("authorization", "")))
        if parts.path == "/auth/logout":
            back = query.get("post_logout_redirect_uri")
            if back and query.get("client_id") == CLIENT:
                return h._send(303, headers={"location": self._sent_back(back)})
            return h._send(200, b"Signed out.", "text/plain")
        return h._send(404, {"type": "about:blank", "status": 404, "title": "Not Found"})

    def _post(self, h, raw):
        path = urlsplit(h.path).path
        if path == "/api/auth":
            try:
                asked = json.loads(raw or b"{}")
            except ValueError:
                return h._send(400, {"type": "about:blank", "status": 400})
            if asked.get("type") != "authCode":
                return h._send(400, {"type": "about:blank", "status": 400})
            status, said = self._authenticate(asked.get("accountName", ""), asked.get("accountSecret", ""),
                                              asked.get("query", ""))
            return h._send(status, said)
        if path == "/login":
            form = dict(parse_qsl(raw.decode("utf-8", "replace")))
            status, said = self._authenticate(form.get("accountName", ""), form.get("accountSecret", ""),
                                              form.get("query", ""))
            if status != 200:
                return h._send(401, b"Wrong name or password.", "text/plain")
            return h._send(303, headers={"location": said["location"]})
        if path == "/auth/token":
            return h._send(*self._token(dict(parse_qsl(raw.decode("utf-8", "replace")))))
        if path == "/jmap/":
            return h._send(*self._jmap(h.headers.get("authorization", ""), raw))
        return h._send(404, {"type": "about:blank", "status": 404, "title": "Not Found"})

    def _form(self, query):
        return ("<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Sign in</title></head><body>"
                "<form method=\"post\" action=\"/login\">"
                f"<input type=\"hidden\" name=\"query\" value=\"{html.escape(query)}\">"
                "<label>Email <input name=\"accountName\" autocomplete=\"username\"></label>"
                "<label>Password <input name=\"accountSecret\" type=\"password\"></label>"
                "<button type=\"submit\">Sign in</button></form></body></html>")

    def _sent_back(self, url):
        if self.back_to is None:
            return url
        back = urlsplit(self.back_to)
        return urlunsplit((back.scheme, back.netloc) + tuple(urlsplit(url)[2:]))

    def _authenticate(self, name, password, query):
        """A sign-in for the authorization request `query`: (200, authenticated and where to go back to), or a refusal."""
        refused = 401, {"type": "about:blank", "status": 401, "title": "Unauthorized",
                        "detail": "Invalid account name or secret."}
        asked = dict(parse_qsl(query))
        if (asked.get("response_type") != "code" or asked.get("client_id") != CLIENT
                or asked.get("redirect_uri") != self.redirect or asked.get("code_challenge_method") != "S256"
                or not asked.get("code_challenge")):
            return 400, {"type": "about:blank", "status": 400, "title": "Bad Request", "detail": "Invalid request."}
        person = self.people.get(name.strip().lower())
        if person is None or person.deleted or person.disabled or not secrets.compare_digest(password, person.password):
            return refused
        code = secrets.token_urlsafe(30)
        with self._lock:
            self._codes[code] = (person.sub, asked.get("nonce"), asked["code_challenge"], asked["redirect_uri"])
        state = {"state": asked["state"]} if "state" in asked else {}
        back = {"code": code, **state, "iss": self.issuer}
        location = f"{asked['redirect_uri']}?{urlencode(back)}"
        return 200, {"type": "authenticated", "location": self._sent_back(location)}

    def _person(self, sub):
        return next((p for p in self.people.values() if p.sub == sub), None)

    def _token(self, form):
        if form.get("client_id") != CLIENT or not secrets.compare_digest(form.get("client_secret", ""), SECRET):
            return 401, {"error": "invalid_client"}
        grant = form.get("grant_type")
        with self._lock:
            if grant == "authorization_code":
                held = self._codes.pop(form.get("code", ""), None)
                if held is None:
                    return 400, {"error": "invalid_grant"}
                sub, nonce, challenge, redirect = held
                verifier = form.get("code_verifier", "")
                if form.get("redirect_uri") != redirect or b64url(hashlib.sha256(verifier.encode()).digest()) != challenge:
                    return 400, {"error": "invalid_grant"}
            elif grant == "refresh_token":
                sub = self._refresh.pop(form.get("refresh_token", ""), None)
                if sub is None:
                    return 400, {"error": "invalid_grant"}
                nonce = None
            else:
                return 400, {"error": "unsupported_grant_type"}
            person = self._person(sub)
            if person is None or person.deleted or person.disabled:
                return 400, {"error": "invalid_grant"}
            access, refresh = secrets.token_urlsafe(70), secrets.token_urlsafe(120)
            self._access[access] = sub
            self._refresh[refresh] = sub
        answer = {"access_token": access, "token_type": "bearer", "expires_in": ACCESS_SECONDS,
                  "refresh_token": refresh, "scope": SCOPE, "username": person.email}
        if grant == "authorization_code":
            answer["id_token"] = self.id_token(person, nonce)
        return 200, answer

    def id_token(self, person, nonce):
        """An ID token for `person` answering `nonce`, signed with its key, at `now()`."""
        now = int(self.now().timestamp())
        header = {"typ": "JWT", "alg": "ES256", "kid": KID}
        claims = {"iss": self.issuer, "sub": person.sub, "aud": CLIENT, "nbf": now, "iat": now, "exp": now + ID_SECONDS,
                  "preferred_username": person.email, "email": person.email, "email_verified": True,
                  "name": person.name}
        if nonce is not None:
            claims["nonce"] = nonce
        signed = b64url(json.dumps(header).encode()) + "." + b64url(json.dumps(claims).encode())
        r, s = decode_dss_signature(self._key.sign(signed.encode(), ec.ECDSA(hashes.SHA256())))
        return signed + "." + b64url(r.to_bytes(32, "big") + s.to_bytes(32, "big"))

    def _userinfo(self, authorization):
        unknown = 401, {"type": "about:blank", "status": 401, "title": "Unauthorized"}
        if not authorization.startswith("Bearer "):
            return unknown
        with self._lock:
            sub = self._access.get(authorization[7:])
        person = None if sub is None else self._person(sub)
        if person is None or person.deleted:
            return unknown
        if person.disabled:
            return 403, {"type": "about:blank", "status": 403, "title": "Forbidden",
                         "detail": "You do not have enough permissions to access this resource."}
        return 200, {"sub": person.sub, "name": person.name, "preferred_username": person.email,
                     "email": person.email, "email_verified": True}

    def _jmap(self, authorization, raw):
        """The directory's page: the query's ids at its position, and the accounts they name."""
        if not secrets.compare_digest(authorization, f"Bearer {API_KEY}"):
            return 401, {"type": "about:blank", "status": 401, "title": "Unauthorized"}
        try:
            calls = {tag: (name, args) for name, args, tag in json.loads(raw or b"{}")["methodCalls"]}
            query = calls["q"][1]
            if calls["g"][0] != "x:Account/get":
                raise KeyError("g")
        except (ValueError, KeyError, TypeError):
            return 400, {"type": "about:blank", "status": 400, "title": "Bad Request"}
        people = sorted((p for p in self.people.values() if not p.deleted), key=lambda p: int(p.sub))
        position, limit = int(query.get("position", 0)), int(query.get("limit", 100))
        page = people[position:position + limit]
        ids = [account_id(p.sub) for p in page]
        listed = [self._account(p) for p in page]
        return 200, {"methodResponses": [
            ["x:Account/query", {"ids": ids, "position": position, "total": len(people), "queryState": "s1"}, "q"],
            ["x:Account/get", {"list": listed, "notFound": [], "state": "s1"}, "g"],
        ], "sessionState": "s1"}

    @staticmethod
    def _account(person):
        permissions = person.permissions
        if person.disabled:
            permissions = {"@type": "Merge", "disabledPermissions": {"authenticate": True}}
        return {"@type": "User", "id": account_id(person.sub), "emailAddress": person.email, "roles": person.roles,
                "permissions": permissions, "usedDiskQuota": person.used,
                "quotas": {} if person.quota is None else {"maxDiskQuota": person.quota}}

    def start(self):
        self._thread.start()
        return self

    def stop(self):
        self.httpd.shutdown()
        self.httpd.server_close()

    def __enter__(self):
        return self.start()

    def __exit__(self, *exc):
        self.stop()

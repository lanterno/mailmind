"""A real Stalwart, as `just test-stalwart` starts it in Docker and provisions it (deploy/stalwart/provision.sh): what the
tests that are marked `stalwart` reach it with.

The recipe names it in these variables, which tests/conftest.py lets through to the tests:

    MAILMIND_STALWART_URL               Stalwart's HTTP listener, on a loopback port (JMAP, OAuth, OpenID Connect)
    MAILMIND_STALWART_IMAP_PORT         IMAP over TLS (993 in the container)
    MAILMIND_STALWART_SMTP_PORT         submission over TLS (465)
    MAILMIND_STALWART_MX_PORT           mail from other servers (25)
    MAILMIND_STALWART_ADMIN_FILE        the customer's admin, `name:password`, a file of its own (0600)
    MAILMIND_STALWART_CLIENT_SECRET_FILE  the webmail's OAuth client secret
    MAILMIND_STALWART_API_KEY_FILE      the read-only API key provision.sh made
    MAILMIND_STALWART_RECOVERY_FILE     the recovery admin, `name:password`, which provision.sh signs in with
    MAILMIND_STALWART_CONTAINER         its container
    MAILMIND_STALWART_HOST_ADDRESS      this machine's address as that container reaches it, by the name RELAY_NAME
    MAILMIND_STALWART_RELAY_CA_FILE     the authority Stalwart trusts beside the real ones, its key and certificate:
                                        a fake relay's certificate comes from it (test_relay.py)

Each secret stays in its file until a call needs it; none is printed. Everything here takes a base URL, so the same
flow can be driven through the proxy in front of Stalwart as well as straight at it.

An install's Stalwart is reached as a browser reaches it, by its public name through the install's Caddy
(`Stalwart.behind`, tests/install): a `Route` says the address that name is reached at, as curl's --resolve does, since
the tests' tripwire lets no name be looked up, and the authority its certificate is checked against, Caddy's own.
There a sign-in also opens the page the webmail sent the browser to, and asks the client's details as that page does.

Run as a program, `python tests/support/stalwart.py prepare` is the harness's step after provisioning: it lets the
tests' own address through Stalwart's bans (they probe paths and fail logins on purpose, and every one of their
connections comes from Docker's bridge) and makes ada and bob. `relay-ca FILE`, its step before Stalwart's last start,
writes a new authority's key and certificate to FILE and prints the certificate, for Stalwart to trust.
"""
import base64
import hashlib
import http.client
import imaplib
import socket
import json
import os
import secrets
import smtplib
import ssl
import sys
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass

DOMAIN = "example.test"
# The repo, where deploy/stalwart/provision.sh is.
ROOT = os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
ISSUER = "https://mail.example.test"
CLIENT_ID = "mailmind-webmail"
# The name the harness's Stalwart reaches this machine by, where a test runs a fake relay (its container's --add-host).
RELAY_NAME = "relay.example.test"
REDIRECT_URI = "https://webmail.example.test/auth/callback"
SCOPE = "openid offline_access urn:ietf:params:oauth:scope:mail"
USING = ["urn:ietf:params:jmap:core", "urn:stalwart:jmap"]

# The people the harness makes, with fictional passwords strong enough for Stalwart's password rules.
PEOPLE = {
    "ada": ("Ada Example", "Lantern-Orchard-Basalt-41"),
    "bob": ("Bob Example", "Copper-Meadow-Quartz-58"),
}


def address(name):
    return f"{name}@{DOMAIN}"


def password(name):
    return PEOPLE[name][1]


def _read(path):
    with open(path) as f:
        return f.read().strip()


@dataclass(frozen=True)
class Route:
    """Where an HTTPS name is reached: `at`, the address its name stands for here (curl's --resolve), and `ca`, the
    file of the authority its certificate must come from. The name itself goes in the handshake (SNI) and the Host."""
    at: str
    ca: str

    def connect(self, host, port=443, timeout=30):
        """An HTTPS connection to `host`, made to `at`, its certificate checked for `host` against `ca`."""
        return _Routed(host, port, self.at, ssl.create_default_context(cafile=self.ca), timeout)


class _Routed(http.client.HTTPSConnection):
    def __init__(self, host, port, at, context, timeout):
        super().__init__(host, port, timeout=timeout, context=context)
        self._at = at

    def connect(self):
        # The address in place of the name, which is never looked up; the name in the handshake, as a browser sends it.
        raw = socket.create_connection((self._at, self.port), self.timeout)
        self.sock = self._context.wrap_socket(raw, server_hostname=self.host)


@dataclass(frozen=True)
class Stalwart:
    url: str
    imap_port: int
    smtp_port: int
    mx_port: int
    admin_file: str
    # The harness's alone: an install's are sealed in MailMind's data or gone, where no test reads them.
    client_secret_file: str | None = None
    api_key_file: str | None = None
    # STALWART_RECOVERY_ADMIN's name:password, which provision.sh signs in with.
    recovery_file: str | None = None
    # The harness's too: what a fake relay on this machine needs.
    container: str | None = None
    host_address: str | None = None
    relay_ca_file: str | None = None
    # How `url`'s name is reached when it is an install's public one (`behind`); None for a URL on loopback.
    route: Route | None = None

    @classmethod
    def from_env(cls):
        """The Stalwart the harness started, or None when no harness named one."""
        env = os.environ
        if not env.get("MAILMIND_STALWART_URL"):
            return None
        return cls(url=env["MAILMIND_STALWART_URL"].rstrip("/"),
                   imap_port=int(env["MAILMIND_STALWART_IMAP_PORT"]),
                   smtp_port=int(env["MAILMIND_STALWART_SMTP_PORT"]),
                   mx_port=int(env["MAILMIND_STALWART_MX_PORT"]),
                   admin_file=env["MAILMIND_STALWART_ADMIN_FILE"],
                   client_secret_file=env["MAILMIND_STALWART_CLIENT_SECRET_FILE"],
                   api_key_file=env["MAILMIND_STALWART_API_KEY_FILE"],
                   recovery_file=env["MAILMIND_STALWART_RECOVERY_FILE"],
                   container=env["MAILMIND_STALWART_CONTAINER"],
                   host_address=env["MAILMIND_STALWART_HOST_ADDRESS"],
                   relay_ca_file=env["MAILMIND_STALWART_RELAY_CA_FILE"])

    @classmethod
    def behind(cls, route, admin_file, imap_port=993, smtp_port=465, mx_port=25):
        """An install's Stalwart, by its public name (the issuer's) through the install's Caddy, which `route` reaches;
        its mail on this machine's own ports. `admin_file` holds the customer's admin as `name:password`."""
        return cls(url=ISSUER, imap_port=imap_port, smtp_port=smtp_port, mx_port=mx_port, admin_file=admin_file,
                   route=route)

    @property
    def by_public_name(self):
        """Whether `url` is the issuer's own, as a browser reaches it: an install's, not the harness's loopback port."""
        return self.url == ISSUER

    # ── secrets, read when a call needs them ─────────────────────────────────

    def admin(self):
        """(name, password) of the customer's admin."""
        name, _, secret = _read(self.admin_file).partition(":")
        return name, secret

    def client_secret(self):
        return _read(self.client_secret_file)

    def api_key(self):
        return _read(self.api_key_file)

    # ── JMAP ──────────────────────────────────────────────────────────────────

    def basic(self, name, secret):
        return "Basic " + base64.b64encode(f"{name}:{secret}".encode()).decode()

    def as_admin(self):
        return self.basic(*self.admin())

    def as_api_key(self):
        return "Bearer " + self.api_key()

    def jmap(self, authorization, calls, base=None):
        """(status, the answer's JSON or text) for a JMAP request of `calls` ([method, args, tag] each)."""
        return post_json((base or self.url) + "/jmap/", {"using": USING, "methodCalls": calls},
                         {"authorization": authorization}, route=self.route)

    def admin_jmap(self, calls):
        status, answer = self.jmap(self.as_admin(), calls)
        assert status == 200, (status, answer)
        return answer["methodResponses"]

    def create_account(self, name, secret, full_name=None):
        """Makes name@example.test with a password, as the customer's admin would; returns its id."""
        domain = self.domain_id()
        account = {"@type": "User", "name": name, "domainId": domain,
                   "credentials": {"0": {"@type": "Password", "secret": secret}}}
        if full_name:
            account["description"] = full_name
        (_, answer, _), = self.admin_jmap([["x:Account/set", {"create": {"a": account}}, "a"]])
        assert "a" in answer.get("created", {}), answer
        return answer["created"]["a"]["id"]

    def domain_id(self):
        (_, answer, _), = self.admin_jmap([["x:Domain/query", {"filter": {}}, "q"],
                                           ["x:Domain/get", {"#ids": {"resultOf": "q", "name": "x:Domain/query",
                                                                      "path": "/ids"}, "properties": ["name"]}, "g"]])[1:]
        return next(d["id"] for d in answer["list"] if d["name"] == DOMAIN)

    def account_id(self, name):
        """The id of name@example.test, or None when there is no such account."""
        (_, query, _), (_, got, _) = self.admin_jmap([
            ["x:Account/query", {"filter": {}}, "q"],
            ["x:Account/get", {"#ids": {"resultOf": "q", "name": "x:Account/query", "path": "/ids"},
                               "properties": ["emailAddress"]}, "g"]])
        return next((a["id"] for a in got["list"] if a.get("emailAddress") == address(name)), None)

    def set_disabled(self, name, disabled):
        """Disables an account (it can no longer sign in) or enables it again, keeping its mail."""
        permissions = ({"@type": "Merge", "disabledPermissions": {"authenticate": True}} if disabled
                       else {"@type": "Inherit"})
        (_, answer, _), = self.admin_jmap([["x:Account/set", {"update": {
            self.account_id(name): {"permissions": permissions}}}, "u"]])
        assert answer.get("updated") is not None and not answer.get("notUpdated"), answer

    def delete_account(self, name):
        (_, answer, _), = self.admin_jmap([["x:Account/set", {"destroy": [self.account_id(name)]}, "d"]])
        assert not answer.get("notDestroyed"), answer

    # ── OpenID Connect ────────────────────────────────────────────────────────

    def discovery(self, base=None):
        return get_json((base or self.url) + "/.well-known/openid-configuration", route=self.route)

    def sign_in(self, name, secret=None, base=None, scope=SCOPE):
        """The authorization-code flow with PKCE, headless, as Stalwart's /login page drives it: /api/auth authCode,
        then authConsent when it asks, then /auth/token for the code it redirected with. Returns the token answer."""
        base = base or self.url
        verifier = _b64(os.urandom(32))
        challenge = _b64(hashlib.sha256(verifier.encode()).digest())
        state, nonce = secrets.token_urlsafe(12), secrets.token_urlsafe(12)
        query = urllib.parse.urlencode({
            "response_type": "code", "client_id": CLIENT_ID, "redirect_uri": REDIRECT_URI, "scope": scope,
            "state": state, "nonce": nonce, "code_challenge": challenge, "code_challenge_method": "S256"})
        status, answer = post_json(base + "/api/auth", {
            "type": "authCode", "accountName": address(name), "accountSecret": secret or password(name),
            "query": query}, route=self.route)
        assert status == 200, (status, answer)
        if answer.get("type") == "consentRequired":
            status, answer = post_json(base + "/api/auth", {
                "type": "authConsent", "token": answer["token"], "query": query, "consent": True}, route=self.route)
            assert status == 200, (status, answer)
        assert answer.get("type") == "authenticated", answer
        location = urllib.parse.urlparse(answer["location"])
        assert f"{location.scheme}://{location.netloc}{location.path}" == REDIRECT_URI, answer["location"]
        params = dict(urllib.parse.parse_qsl(location.query))
        assert params["state"] == state, params.keys()
        status, token = self.token({"grant_type": "authorization_code", "code": params["code"],
                                    "redirect_uri": REDIRECT_URI, "code_verifier": verifier}, base)
        assert status == 200, (status, token)
        token["nonce"] = nonce
        return token

    def token(self, form, base=None):
        """(status, answer) of /auth/token for `form`, with the webmail's client id and secret."""
        form = {**form, "client_id": CLIENT_ID, "client_secret": self.client_secret()}
        return post_form((base or self.url) + "/auth/token", form, route=self.route)

    def refresh(self, refresh_token, base=None):
        return self.token({"grant_type": "refresh_token", "refresh_token": refresh_token}, base)

    def userinfo(self, access_token, base=None):
        """(status, answer) of /auth/userinfo for a bearer token."""
        return request((base or self.url) + "/auth/userinfo", headers={"authorization": "Bearer " + access_token},
                       route=self.route)

    # ── IMAP and SMTP ─────────────────────────────────────────────────────────

    def imap(self):
        """An IMAP connection over TLS to Stalwart, its self-signed certificate taken as it is."""
        return imaplib.IMAP4_SSL("127.0.0.1", self.imap_port, ssl_context=_trusting(), timeout=15)

    def smtp(self):
        """A submission connection over TLS, greeted."""
        # Named here, or smtplib asks for this machine's own name, with a DNS lookup where that has no domain.
        s = smtplib.SMTP_SSL("127.0.0.1", self.smtp_port, "client.example.test", context=_trusting(), timeout=15)
        s.ehlo()
        return s

    def deliver(self, sender, to, subject, body="Hello from the harness.\r\n"):
        """Sends a message as `sender` (a person the harness made) over submission with AUTH PLAIN, to one of its
        people, or to a whole address elsewhere."""
        to = to if "@" in to else address(to)
        message = (f"From: {address(sender)}\r\nTo: {to}\r\nSubject: {subject}\r\n"
                   f"Message-ID: <{secrets.token_hex(8)}@{DOMAIN}>\r\n\r\n{body}")
        with self.smtp() as s:
            s.login(address(sender), password(sender))
            s.sendmail(address(sender), [to], message)


class SignIn:
    """Stalwart as the provider the served program signs people in through (served.served_install): its issuer, and a
    browser's sign-in, headless, through it. Stalwart sends each sign-in back to the redirect URI it was provisioned
    with, on the webmail's public name; the browser here comes back to the served program's origin, which it is told as
    it starts (`send_back_to`), as that name would take it there through the install's proxy.

    On an install (`Stalwart.behind`) the browser is the webmail's by its public name too (tests/install's), and the
    whole way goes through Caddy: the authorization endpoint's page opened where the webmail sent it, the client's
    details asked as that page's script asks them, its sign-in, and the way back on the webmail's name."""

    issuer = ISSUER

    def __init__(self, stalwart):
        self.stalwart = stalwart
        self.back_to = None

    def send_back_to(self, origin):
        self.back_to = origin

    def sign_in(self, browser, name, secret=None):
        """`name` signed in on `browser` (an app_client.AppClient, or one with its navigate, get and page_token):
        /auth/login, Stalwart's /api/auth for the authorization request it was sent to (authCode, then authConsent if
        it asks), and the way back. Returns (status, what Stalwart said) where Stalwart refused, else the way back's
        answer."""
        from app_client import NAVIGATION
        login = browser.navigate("/auth/login")
        assert login.status == 302, f"/auth/login answered {login.status}"
        authorize = urllib.parse.urlsplit(login.headers["location"])
        assert f"{authorize.scheme}://{authorize.netloc}" == ISSUER, "the sign-in went elsewhere"
        route = self.stalwart.route
        if self.stalwart.by_public_name:
            # The redirect followed, as a browser follows it: Stalwart's sign-in page, then its client lookup.
            status, _ = request(login.headers["location"], headers={"accept": "text/html"}, route=route)
            assert status == 200, f"Stalwart's sign-in page answered {status}"
            status, client = request(f"{self.stalwart.url}/api/auth/client?{authorize.query}", route=route)
            assert status == 200 and isinstance(client, dict) and client.get("redirectHost") == urllib.parse.urlsplit(REDIRECT_URI).hostname, \
                (status, client)
        status, answer = post_json(self.stalwart.url + "/api/auth", {
            "type": "authCode", "accountName": address(name), "accountSecret": secret or password(name),
            "query": authorize.query}, route=route)
        if status == 200 and answer.get("type") == "consentRequired":
            status, answer = post_json(self.stalwart.url + "/api/auth", {
                "type": "authConsent", "token": answer["token"], "query": authorize.query, "consent": True},
                route=route)
        if status != 200 or answer.get("type") != "authenticated":
            return status, answer
        back = urllib.parse.urlsplit(answer["location"])
        assert f"{back.scheme}://{back.netloc}{back.path}" == REDIRECT_URI, "Stalwart sent the sign-in elsewhere"
        returned = browser.get(f"{back.path}?{back.query}", headers={"X-CSRF-Token": None, **NAVIGATION,
                                                                    "Sec-Fetch-Site": "same-site"})
        if returned.status in (200, 303):
            browser.csrf = browser.page_token()
        return returned


def sasl_oauthbearer(user, token):
    return f"n,a={user},\x01auth=Bearer {token}\x01\x01"


def sasl_xoauth2(user, token):
    return f"user={user}\x01auth=Bearer {token}\x01\x01"


def jwt_parts(token):
    """(header, claims) of a JWT, unverified: for reading what Stalwart signs, not for trusting it."""
    head, body, _ = token.split(".")
    return json.loads(_unb64(head)), json.loads(_unb64(body))


def _b64(raw):
    return base64.urlsafe_b64encode(raw).rstrip(b"=").decode()


def _unb64(text):
    return base64.urlsafe_b64decode(text + "=" * (-len(text) % 4))


def _trusting():
    # Stalwart's certificate in the harness is its own, made at first start for a name that isn't 127.0.0.1.
    context = ssl.create_default_context()
    context.check_hostname = False
    context.verify_mode = ssl.CERT_NONE
    return context


# ── HTTP, with urllib, or http.client on a route: nothing here follows a redirect ───────────────────────────────

class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


_opener = urllib.request.build_opener(_NoRedirect)


def request(url, data=None, headers=None, method=None, route=None):
    """(status, the answer's JSON, or its text when it isn't JSON). With a `route`, an HTTPS URL's name is reached
    where it says (Route)."""
    headers = {"accept": "application/json", **(headers or {})}
    if route is not None:
        status, raw = _routed(url, data, headers, method, route)
    else:
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with _opener.open(req, timeout=30) as r:
                status, raw = r.status, r.read()
        except urllib.error.HTTPError as e:
            status, raw = e.code, e.read()
    try:
        return status, json.loads(raw)
    except ValueError:
        return status, raw.decode(errors="replace")


def _routed(url, data, headers, method, route):
    parts = urllib.parse.urlsplit(url)
    assert parts.scheme == "https", f"a route leads to HTTPS alone: {parts.scheme}"
    conn = route.connect(parts.hostname, parts.port or 443)
    try:
        path = parts.path or "/"
        conn.request(method or ("POST" if data is not None else "GET"),
                     f"{path}?{parts.query}" if parts.query else path, body=data, headers=headers)
        r = conn.getresponse()
        return r.status, r.read()
    finally:
        conn.close()


def get_json(url, route=None):
    status, answer = request(url, route=route)
    assert status == 200, (url, status, answer)
    return answer


def post_json(url, body, headers=None, route=None):
    return request(url, json.dumps(body).encode(), {"content-type": "application/json", **(headers or {})},
                   route=route)


def post_form(url, form, route=None):
    return request(url, urllib.parse.urlencode(form).encode(),
                   {"content-type": "application/x-www-form-urlencoded"}, route=route)


def prepare(stalwart, allowed):
    """The harness's step after provisioning: Stalwart never bans `allowed` (Docker's bridge, which every one of the
    tests' connections comes from), as provision.sh put it on the allowed list (WEBMAIL_FROM), and ada and bob are
    made."""
    (_, answer, _), = stalwart.admin_jmap([["x:AllowedIp/get", {"properties": ["address"]}, "a"]])
    assert allowed in [one["address"] for one in answer["list"]], answer
    for name, (full_name, secret) in PEOPLE.items():
        stalwart.create_account(name, secret, full_name)


def relay_ca(path):
    """A new authority, its key and certificate in one PEM file at `path`, this user's alone; its certificate, as PEM."""
    import trustme
    ca = trustme.CA()
    with open(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as f:
        f.write(ca.private_key_pem.bytes() + ca.cert_pem.bytes())
    return ca.cert_pem.bytes().decode()


if __name__ == "__main__":
    if sys.argv[1:2] == ["relay-ca"] and len(sys.argv) == 3:
        print(relay_ca(sys.argv[2]))
        sys.exit()
    if sys.argv[1:2] != ["prepare"] or len(sys.argv) != 3:
        sys.exit("usage: stalwart.py prepare <the network to let through, e.g. 172.17.0.0/16> | relay-ca <a new file>")
    harness = Stalwart.from_env()
    if harness is None:
        sys.exit("MAILMIND_STALWART_URL is not set: `just test-stalwart` sets it")
    prepare(harness, sys.argv[2])

"""A stand-in for Microsoft's sign-in on a loopback port: what a person's own MailMind signs in to an Outlook account
through (core/crates/mm-oauth's `installed`), shaped as login.microsoftonline.com's v2.0 endpoints answer an installed
app.

- GET /authorize?<the authorization request>: the page a browser is sent to. It sends the browser straight back to the
  app's own port on localhost, with a code for whoever signs in here (`person`), or with what they do instead (`says`,
  an OAuth error: "access_denied" where they say no).
- POST /token: `authorization_code` (no secret: PKCE S256, the redirect URI, each code once) and `refresh_token` answer
  an opaque access token and a new refresh token, the one before still good, as Microsoft's is. A refresh token no longer
  good, or a code used, is `invalid_grant`. A client secret sent is refused, as a public client's is.

`person` is who signs in in the browser, the address asked for unless a test says another. `holder` says whose mailbox
an access token opens, which the fake IMAP and SMTP servers take token logins by. `end` ends a person's sign-in, and
`expire_access` the access tokens given so far. `asked` keeps each authorization request, and `grants` each token
request's kind, in order."""
import base64
import hashlib
import json
import secrets
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qsl, urlencode, urlsplit

CLIENT = "mailmind-test"
SCOPES = {"https://outlook.office.com/IMAP.AccessAsUser.All", "https://outlook.office.com/SMTP.Send", "offline_access"}
# An organisation's refresh token may be this long, longer than the Mac's Keychain takes in one piece.
LONG = 2600


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def answer(self, status, body=b"", **headers):
        self.send_response(status)
        for name, value in headers.items():
            self.send_header(name.replace("_", "-"), value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def said(self, status, **answer):
        self.answer(status, json.dumps(answer).encode(), Content_Type="application/json")

    def do_GET(self):
        at = urlsplit(self.path)
        if at.path != "/authorize":
            return self.answer(404)
        self.answer(302, Location=self.server.fake.back(dict(parse_qsl(at.query))))

    def do_POST(self):
        form = dict(parse_qsl(self.rfile.read(int(self.headers["Content-Length"])).decode(), keep_blank_values=True))
        if urlsplit(self.path).path != "/token":
            return self.answer(404)
        status, answer = self.server.fake.token(form)
        self.said(status, **answer)


class FakeMicrosoft:
    def __init__(self):
        self.person = None                      # who signs in: the address asked for, or another
        self.says = None                        # what comes back in a code's place
        self.asked, self.grants = [], []
        self._codes, self._access, self._refresh = {}, {}, {}
        self._server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self._server.fake = self
        self.url = f"http://127.0.0.1:{self._server.server_port}"

    def __enter__(self):
        threading.Thread(target=self._server.serve_forever, daemon=True).start()
        return self

    def __exit__(self, *exc):
        self._server.shutdown()
        self._server.server_close()

    def back(self, asked):
        """Where the browser goes from the sign-in's page: back to the app."""
        assert asked["client_id"] == CLIENT and asked["response_type"] == "code"
        assert set(asked["scope"].split()) == SCOPES and asked["code_challenge_method"] == "S256"
        assert urlsplit(asked["redirect_uri"]).hostname == "localhost", "Microsoft takes no other name for this machine"
        self.asked.append(asked)
        if self.says:
            said = {"error": self.says, "error_description": "AADSTS65004: the person declined."}
        else:
            code = "0." + secrets.token_urlsafe(24)
            self._codes[code] = (self.person or asked["login_hint"], asked["redirect_uri"], asked["code_challenge"])
            said = {"code": code, "session_state": secrets.token_hex(8)}
        return asked["redirect_uri"] + "/?" + urlencode({**said, "state": asked["state"]})

    def token(self, form):
        self.grants.append(form.get("grant_type"))
        who = None
        if form.get("client_id") == CLIENT and "client_secret" not in form:
            if form["grant_type"] == "authorization_code":
                who, redirect, challenge = self._codes.pop(form["code"], (None, None, None))
                proof = base64.urlsafe_b64encode(hashlib.sha256(form["code_verifier"].encode()).digest()).rstrip(b"=")
                if who and (redirect, challenge) != (form["redirect_uri"], proof.decode()):
                    who = None
            elif form["grant_type"] == "refresh_token":
                who = self._refresh.get(form["refresh_token"])
        if who is None:
            return 400, {"error": "invalid_grant", "error_description": "AADSTS70008: expired or revoked."}
        access, refresh = "EwB" + secrets.token_urlsafe(24), secrets.token_urlsafe(LONG)[:LONG]
        self._access[access], self._refresh[refresh] = who, who
        return 200, {"token_type": "Bearer", "scope": " ".join(sorted(SCOPES)), "expires_in": 3599,
                     "access_token": access, "refresh_token": refresh}

    def holder(self, access):
        return self._access.get(access)

    def end(self, person):
        for given in (self._access, self._refresh):
            for token in [token for token, who in given.items() if who == person]:
                del given[token]

    def expire_access(self):
        self._access.clear()

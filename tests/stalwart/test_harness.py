"""What the webmail relies on Stalwart for, pinned against the real one `just test-stalwart` starts and provisions as an
install does (deploy/stalwart/provision.sh): the issuer it names, how its tokens last and rotate, that they open IMAP
and submission, what a disabled person can no longer do, how far the read-only API key reaches, and that no one can
register an OAuth client of their own, that provisioning it again sends nothing, and whose mail it takes only so much of.

The tests share one Stalwart and change it (a person is disabled, mail is sent), so each makes the people it changes.
"""
import imaplib
import os
import re
import secrets
import smtplib
import subprocess
import time
import urllib.parse

import pytest

import stalwart as sw

pytestmark = pytest.mark.stalwart

# Whether Stalwart cuts an IMAP connection already IDLE when its person is disabled, within IDLE_WATCH seconds. The
# webmail's IMAP connections (kept and IDLE ones) don't count on it: they are retired and reopened on their own clock.
DISABLED_IDLE_IS_CUT = False
IDLE_WATCH = 20


def new_person(stalwart, prefix):
    """A person of this test's own: (name, password)."""
    name = f"{prefix}{secrets.token_hex(3)}"
    secret = f"Granite-{secrets.token_hex(6)}-Harbour"
    stalwart.create_account(name, secret, f"{prefix.title()} Example")
    return name, secret


def wait_for(what, check, seconds=60):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        found = check()
        if found:
            return found
        time.sleep(0.5)
    raise AssertionError(f"{what} didn't happen within {seconds} s")


# ── the issuer and its tokens ─────────────────────────────────────────────────

def test_the_issuer_is_the_mail_name_and_the_browser_endpoints_are_on_its_origin(stalwart):
    found = stalwart.discovery()
    assert found["issuer"] == sw.ISSUER
    for endpoint in ("authorization_endpoint", "end_session_endpoint"):
        url = urllib.parse.urlparse(found[endpoint])
        assert f"{url.scheme}://{url.netloc}" == sw.ISSUER, (endpoint, found[endpoint])
    assert found["id_token_signing_alg_values_supported"] == ["ES256"]


def test_an_id_token_is_es256_with_the_default_key_and_names_the_person(stalwart):
    token = stalwart.sign_in("ada")
    header, claims = sw.jwt_parts(token["id_token"])
    assert (header["alg"], header["kid"]) == ("ES256", "default")
    assert claims["iss"] == sw.ISSUER
    assert claims["aud"] == sw.CLIENT_ID
    assert claims["nonce"] == token["nonce"]
    assert claims["email"] == sw.address("ada") and claims["email_verified"] is True
    status, info = stalwart.userinfo(token["access_token"])
    assert status == 200 and info["sub"] == claims["sub"] and info["email"] == sw.address("ada")


def test_a_token_lasts_an_hour_and_each_refresh_rotates_it(stalwart):
    token = stalwart.sign_in("ada")
    assert token["expires_in"] == 3600
    assert token["refresh_token"]
    seen = {token["refresh_token"]}
    current = token["refresh_token"]
    for _ in range(3):
        status, renewed = stalwart.refresh(current)
        assert status == 200, renewed
        assert renewed["expires_in"] == 3600
        assert renewed["refresh_token"] not in seen
        seen.add(renewed["refresh_token"])
        current = renewed["refresh_token"]


def refreshed(stalwart, refresh_token):
    status, renewed = stalwart.refresh(refresh_token)
    assert status == 200, renewed
    return renewed["refresh_token"]


def test_a_refresh_token_whose_successor_was_used_is_refused_and_ends_that_sign_in_alone(stalwart):
    first = stalwart.sign_in("ada")["refresh_token"]
    other_sign_in = stalwart.sign_in("ada")["refresh_token"]
    second = refreshed(stalwart, first)
    third = refreshed(stalwart, second)

    assert stalwart.refresh(first) == (400, {"error": "invalid_grant"})
    assert stalwart.refresh(third) == (400, {"error": "invalid_grant"})
    assert stalwart.refresh(other_sign_in)[0] == 200


def test_the_refresh_token_before_the_last_still_works_until_the_last_is_used(stalwart):
    # Stalwart's grace for an answer that was lost on its way: the webmail always keeps the newest one, so it never
    # leans on this, but a retry after a lost answer isn't a reuse.
    first = stalwart.sign_in("ada")["refresh_token"]
    refreshed(stalwart, first)
    assert stalwart.refresh(first)[0] == 200


# ── tokens open IMAP and submission ───────────────────────────────────────────

@pytest.mark.parametrize("mechanism, build", [("OAUTHBEARER", sw.sasl_oauthbearer), ("XOAUTH2", sw.sasl_xoauth2)])
def test_a_token_opens_imap_and_submission(stalwart, mechanism, build):
    token = stalwart.sign_in("ada")["access_token"]
    imap = stalwart.imap()
    try:
        status, _ = imap.authenticate(mechanism, lambda _: build(sw.address("ada"), token).encode())
        assert status == "OK"
        assert imap.select("INBOX")[0] == "OK"
    finally:
        imap.logout()
    with stalwart.smtp() as smtp:
        assert mechanism in smtp.esmtp_features["auth"].split()
        code, _ = smtp.docmd("AUTH", f"{mechanism} " + sw._b64(build(sw.address("ada"), token).encode()))
        assert code == 235


def test_a_token_opens_its_own_persons_mailbox_whatever_user_it_names(stalwart):
    subject = f"For ada alone {secrets.token_hex(4)}"
    stalwart.deliver("bob", "ada", subject)
    token = stalwart.sign_in("ada")["access_token"]

    def found():
        imap = stalwart.imap()
        try:
            imap.authenticate("OAUTHBEARER", lambda _: sw.sasl_oauthbearer(sw.address("bob"), token).encode())
            imap.select("INBOX", readonly=True)
            _, (hits,) = imap.search(None, "SUBJECT", f'"{subject}"')
            return bool(hits.split())
        finally:
            imap.logout()

    wait_for("ada's message seen through her token named for bob", found)


# ── a disabled person ─────────────────────────────────────────────────────────

def test_a_disabled_person_is_refused_userinfo_imap_and_submission(stalwart):
    name, secret = new_person(stalwart, "dora")
    token = stalwart.sign_in(name, secret)["access_token"]
    assert stalwart.userinfo(token)[0] == 200
    stalwart.set_disabled(name, True)

    assert stalwart.userinfo(token)[0] == 403
    imap = stalwart.imap()
    with pytest.raises(imaplib.IMAP4.abort):
        imap.authenticate("OAUTHBEARER", lambda _: sw.sasl_oauthbearer(sw.address(name), token).encode())
    with stalwart.smtp() as smtp:
        code, _ = smtp.docmd("AUTH", "OAUTHBEARER " + sw._b64(sw.sasl_oauthbearer(sw.address(name), token).encode()))
        assert code == 550


def test_whether_an_open_idle_is_cut_when_its_person_is_disabled(stalwart):
    name, secret = new_person(stalwart, "ida")
    token = stalwart.sign_in(name, secret)["access_token"]
    imap = stalwart.imap()
    imap.authenticate("OAUTHBEARER", lambda _: sw.sasl_oauthbearer(sw.address(name), token).encode())
    imap.select("INBOX")
    tag = imap._new_tag().decode()
    imap.send(f"{tag} IDLE\r\n".encode())
    assert imap.readline().startswith(b"+")
    stalwart.set_disabled(name, True)

    cut = False
    deadline = time.monotonic() + IDLE_WATCH
    try:
        while (left := deadline - time.monotonic()) > 0:
            imap.socket().settimeout(left)
            line = imap.readline()
            if not line or line.startswith(b"* BYE"):
                cut = True
                break
    except TimeoutError:
        pass
    except (OSError, imaplib.IMAP4.abort):
        cut = True
    finally:
        try:
            imap.shutdown()
        except OSError:
            pass
    assert cut is DISABLED_IDLE_IS_CUT


# ── the read-only API key ─────────────────────────────────────────────────────

def test_the_api_key_pages_every_account_and_reads_roles(stalwart):
    key = stalwart.as_api_key()
    ids, position, total = [], 0, None
    while total is None or position < total:
        status, answer = stalwart.jmap(key, [["x:Account/query", {"position": position, "limit": 1,
                                                                   "calculateTotal": True}, "q"]])
        assert status == 200, answer
        (_, page, _), = answer["methodResponses"]
        total = page["total"]
        assert len(page["ids"]) == 1
        ids += page["ids"]
        position += 1
    assert len(set(ids)) == total >= 3
    status, answer = stalwart.jmap(key, [["x:Account/get", {"ids": ids, "properties": ["emailAddress", "roles"]}, "g"]])
    assert status == 200, answer
    (_, got, _), = answer["methodResponses"]
    roles = {a.get("emailAddress"): a.get("roles") for a in got["list"]}
    admin, _ = stalwart.admin()
    assert roles[sw.address(admin)] == {"@type": "Admin"}
    assert roles[sw.address("ada")] != {"@type": "Admin"}


def test_the_api_key_cannot_change_an_account(stalwart):
    status, answer = stalwart.jmap(stalwart.as_api_key(), [["x:Account/set", {"create": {"x": {
        "@type": "User", "name": "mallory", "domainId": stalwart.domain_id(),
        "credentials": {"0": {"@type": "Password", "secret": "Never-Made-Basalt-99"}}}}}, "c"]])
    if status == 200:
        (kind, result, _), = answer["methodResponses"]
        assert kind == "error" or "x" not in result.get("created", {}), answer
    else:
        assert status in (401, 403), answer
    assert stalwart.account_id("mallory") is None


# ── no one registers a client of their own ────────────────────────────────────

# What Stalwart answers a registration at each spelling of /auth/register, as provisioned (the proxy in front refuses
# every one of them first, s06). None registers a client.
REGISTER = {
    "/auth/register": 403,
    "/auth/register/": 403,
    "//auth//register": 404,
    "/AUTH/REGISTER": 403,
    "/auth/%72egister": 404,
}


@pytest.mark.parametrize("path", list(REGISTER))
def test_no_client_can_register_itself(stalwart, path):
    status, answer = sw.post_json(stalwart.url + path, {
        "redirect_uris": ["https://elsewhere.example.test/cb"], "client_name": "Not ours",
        "grant_types": ["authorization_code"], "token_endpoint_auth_method": "none"})
    assert status not in (200, 201), (path, answer)
    assert status == REGISTER[path], (path, status, answer)


# ── provisioning, once ────────────────────────────────────────────────────────

def test_provisioning_a_stalwart_that_holds_the_domain_again_is_refused_with_nothing_sent(stalwart, tmp_path):
    domains = stalwart.admin_jmap([["x:Domain/get", {"properties": ["name"]}, "g"]])[0][1]["list"]
    throwaway = tmp_path / "throwaway"
    throwaway.write_text(secrets.token_hex(16) + "\n")
    throwaway.chmod(0o600)
    key_read, key_write = os.pipe()
    env = {"PATH": os.environ["PATH"], "STALWART_URL": stalwart.url, "MAIL_DOMAIN": sw.DOMAIN,
           "MAIL_NAME": f"mail.{sw.DOMAIN}", "WEBMAIL_NAME": f"webmail.{sw.DOMAIN}", "ADMIN_NAME": "admin",
           "ADMIN_PASSWORD_FILE": str(throwaway), "CLIENT_SECRET_FILE": str(throwaway),
           "RECOVERY_CREDS_FILE": stalwart.recovery_file}
    try:
        # The API key would come out on file descriptor 3, as the install reads it.
        went = subprocess.run(["bash", "-c", f"exec deploy/stalwart/provision.sh identity 3>&{key_write}"],
                              cwd=sw.ROOT, env=env, capture_output=True, text=True, timeout=120,
                              pass_fds=(key_write,))
    finally:
        os.close(key_write)
    with os.fdopen(key_read) as key:
        assert key.read() == ""
    assert went.returncode == 7, went.stderr
    assert f"already holds {sw.DOMAIN}, so nothing was sent" in went.stderr
    assert stalwart.admin_jmap([["x:Domain/get", {"properties": ["name"]}, "g"]])[0][1]["list"] == domains


# ── how much mail it takes in ────────────────────────────────────────────────

# Stalwart's own limits: this many connections in a second from one address, and messages in an hour from one domain to
# one person. The webmail sends everyone's mail from one address, and gives up on a message after five minutes.
IN_A_SECOND, IN_AN_HOUR = 5, 25


def test_colleagues_may_write_to_someone_as_often_as_they_like(stalwart):
    name, _ = new_person(stalwart, "busy")
    for n in range(IN_AN_HOUR + IN_A_SECOND):       # each on a connection of its own, one after another
        stalwart.deliver(("ada", "bob")[n % 2], name, f"Message {n}")


def test_another_server_s_mail_to_someone_is_still_limited(stalwart):
    name, _ = new_person(stalwart, "spared")
    taken = 0
    with pytest.raises(smtplib.SMTPRecipientsRefused) as refused:
        for n in range(IN_AN_HOUR + 1):
            time.sleep(1 / IN_A_SECOND)
            with smtplib.SMTP("127.0.0.1", stalwart.mx_port, "mx.elsewhere.example.test", timeout=30) as s:
                s.sendmail("x@limited.example.test", [sw.address(name)],
                           f"From: x@limited.example.test\r\nSubject: Message {n}\r\n\r\nHello.\r\n")
            taken += 1
    (code, _), = refused.value.recipients.values()
    assert (taken, code) == (IN_AN_HOUR, 452)


# ── its admin page, and what a mailbox starts with ───────────────────────────

def test_the_admin_page_is_the_one_made_for_this_stalwart(stalwart):
    """Stalwart downloads its admin page, by default the newest there is, and refuses one that asks for a newer
    Stalwart: /admin is then 404, with nobody able to add a person. provision.sh pins one that runs on this version."""
    with open(os.path.join(sw.ROOT, "deploy/stalwart/provision.sh")) as script:
        pinned = re.search(r"^readonly ADMIN_PAGE=(\S+)$", script.read(), re.M).group(1)
    assert re.search(r"/download/v\d+\.\d+\.\d+/", pinned), f"{pinned} names no one version"
    (_, pages, _), = stalwart.admin_jmap([["x:Application/get", {"properties": ["resourceUrl"]}, "g"]])
    assert [page["resourceUrl"] for page in pages["list"]] == [pinned]
    wait_for("the admin page", lambda: sw.request(f"{stalwart.url}/admin/", headers={"accept": "text/html"})[0] == 200)


def test_a_new_person_s_mailbox_has_an_archive(stalwart):
    name, secret = new_person(stalwart, "arlo")
    token = stalwart.sign_in(name, secret)["access_token"]
    imap = stalwart.imap()
    try:
        imap.authenticate("OAUTHBEARER", lambda _: sw.sasl_oauthbearer(sw.address(name), token).encode())
        _, folders = imap.list()
    finally:
        imap.logout()
    assert [line for line in folders if b"\\Archive" in line and line.endswith(b'"Archive"')], folders


def test_a_message_is_found_by_its_message_id(stalwart):
    """Stalwart's search index leaves the headers out until it is told, and answers such a search with nothing."""
    name, secret = new_person(stalwart, "iris")
    token = stalwart.sign_in(name, secret)["access_token"]
    imap = stalwart.imap()
    try:
        imap.authenticate("OAUTHBEARER", lambda _: sw.sasl_oauthbearer(sw.address(name), token).encode())
        raw = b"From: ada@example.test\r\nSubject: Found\r\nMessage-ID: <found@example.test>\r\n\r\nHello.\r\n"
        assert imap.append("INBOX", None, None, raw)[0] == "OK"
        imap.select("INBOX")
        found = lambda: imap.uid("SEARCH", "HEADER", "Message-ID", '"<found@example.test>"')[1][0]
        wait_for("the message in the index", found)
    finally:
        imap.logout()


# ── the webmail's addresses, after a restore ─────────────────────────────────

WEBMAIL_REASON = "MailMind's webmail"


def _allowed(stalwart):
    """(address, reason) of each entry on Stalwart's allowed list."""
    (_, found, _), = stalwart.admin_jmap([["x:AllowedIp/get", {"properties": ["address", "reason"]}, "g"]])
    return {(entry["address"], entry["reason"]) for entry in found["list"]}


def _webmail_s(stalwart):
    return {address for address, reason in _allowed(stalwart) if reason == WEBMAIL_REASON}


def _allow(stalwart, webmail_from):
    """provision.sh allowed, as restore.sh runs it, with WEBMAIL_FROM `webmail_from`."""
    env = {"PATH": os.environ["PATH"], "STALWART_URL": stalwart.url, "WEBMAIL_FROM": webmail_from,
           "RECOVERY_CREDS_FILE": stalwart.recovery_file}
    return subprocess.run(["deploy/stalwart/provision.sh", "allowed"], cwd=sw.ROOT, env=env, capture_output=True,
                          text=True, timeout=120)


def test_a_restored_stalwart_s_allowed_list_takes_this_server_s_addresses_in_place_of_the_old_server_s(stalwart):
    """A backup restored onto a new server holds the old server's addresses on Stalwart's allowed list: restore.sh puts
    the new server's there in their place (provision.sh allowed), and leaves an entry of the admin's own."""
    harness = _webmail_s(stalwart)
    assert harness, "provision.sh allowed the harness's address"
    (_, made, _), = stalwart.admin_jmap([["x:AllowedIp/set", {"create": {"own": {
        "address": "198.51.100.40", "reason": "the admin's office"}}}, "s"]])
    own = made["created"]["own"]["id"]
    try:
        # The server the backup was taken on, beside the harness's own address.
        went = _allow(stalwart, ",".join(sorted(harness) + ["192.0.2.10/32"]))
        assert went.returncode == 0, went.stderr
        assert _webmail_s(stalwart) == harness | {"192.0.2.10"}
        # Restored onto a server whose addresses differ: the old one's goes, each new one is there once.
        went = _allow(stalwart, ",".join(sorted(harness) + ["203.0.113.5/32", "2001:db8::20/128"]))
        assert went.returncode == 0, went.stderr
        assert _webmail_s(stalwart) == harness | {"203.0.113.5", "2001:db8::20"}
        assert ("198.51.100.40", "the admin's office") in _allowed(stalwart)
    finally:
        _allow(stalwart, ",".join(sorted(harness)))
        stalwart.admin_jmap([["x:AllowedIp/set", {"destroy": [own]}, "d"]])
    assert _webmail_s(stalwart) == harness


# ── the webmail's address is never banned ────────────────────────────────────

# Stalwart's default ban on failed logins (x:Security's authBanRate): an address with more in a day is banned.
AUTH_BAN_RATE = 100


def test_more_failed_logins_than_stalwart_bans_for_leave_the_webmails_address_let_in(stalwart):
    """Every person's IMAP and SMTP reach Stalwart from the webmail's one address, so one person's token that stopped
    working, tried again and again, must not ban it for everyone: provision.sh puts it on the allowed list
    (WEBMAIL_FROM, here the harness's bridge). Last in this file, as a ban would shut out every test after it."""
    allowed = stalwart.admin_jmap([["x:AllowedIp/get", {"properties": ["address"]}, "g"]])[0][1]["list"]
    assert allowed, "provision.sh allowed the webmail's address"
    for _ in range(AUTH_BAN_RATE + 10):
        imap = stalwart.imap()
        try:
            with pytest.raises(imaplib.IMAP4.error):
                imap.authenticate("OAUTHBEARER", lambda _: sw.sasl_oauthbearer(sw.address("ada"), "not-a-token").encode())
        finally:
            try:
                imap.logout()
            except (imaplib.IMAP4.abort, OSError):
                pass
    token = stalwart.sign_in("ada")["access_token"]
    imap = stalwart.imap()
    try:
        assert imap.authenticate("OAUTHBEARER", lambda _: sw.sasl_oauthbearer(sw.address("ada"), token).encode())[0] == "OK"
    finally:
        imap.logout()

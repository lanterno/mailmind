"""Every route an App answers, and what it answers a webmail person (served.served_people), signed in: allowed, or the
refusal its use case gives, which no route makes by asking the shell.

`WEBMAIL` lists every route of the schema document (route_tables.every_route), so a route added tomorrow fails
`test_every_route_says_what_it_answers_in_the_webmail` until it says here what a webmail person may do with it.
"""
import pytest

import conftest
import problems
import route_tables
import served

ADA = "ada@example.test"

ALLOWED = "allowed"
# The page, its assets and the places its URLs name: the page, as the desktop's.
PAGE = ALLOWED

# The use cases' words (core/crates/mm-accounts/src/directory.rs, account.rs and mm-store/src/export.rs).
ONLY_PROVISIONED = "this webmail reads only the mailbox you signed in with"
PROVISIONED_KEPT = "this mailbox is the one you signed in with, and can't be removed here"
PROVISIONED_REFUSED = "this mailbox is the install's: its server and sign-in can't be changed"
NO_BRIDGE = "this webmail reaches no Proton Bridge"
INSTALL_KEYS = "this webmail's AI key is the install's, which its admin keeps"
NO_SNAPSHOT = "this webmail's database opens only on its server: export your mail as a zip instead"
# The routes' own (core/crates/mm-server/src/routes/programs.rs), in any App that serves a page.
NO_PROGRAMS = "Programs are let in from the Mac app, or with mailmind-server mcp."
KEYCHAIN = {"style": "keychain", "value": "a-password-0000"}


def refused(words, body=None):
    """The refusal a webmail person's request is given, with the body it is asked with (a GET's is None)."""
    return ("refused", words, body)


def absent(words, body=None):
    """What a webmail person is told of something this App doesn't have, as `refused` says one."""
    return ("absent", words, body)


WEBMAIL = {
    ("GET", "/"): PAGE, ("GET", "/all"): PAGE, ("GET", "/all/{place}"): PAGE, ("GET", "/assets/{file}"): PAGE,
    ("GET", "/brief/{place}"): PAGE, ("GET", "/documents"): PAGE, ("GET", "/m/{place}"): PAGE, ("GET", "/next"): PAGE,
    ("GET", "/next/{rest}"): PAGE, ("GET", "/p/{place}"): PAGE, ("GET", "/search"): PAGE,
    # Accounts: their mailbox alone, which they keep and log in to with their sign-in. Its alias and signature change;
    # how it is reached doesn't.
    ("GET", "/api/accounts"): ALLOWED, ("GET", "/api/account-health"): ALLOWED, ("GET", "/api/accounts/preset"): ALLOWED,
    ("POST", "/api/accounts/add"): refused(ONLY_PROVISIONED, {"email": "new@example.test", "type": "imap",
                                                              "host": "imap.example.test", "credential": KEYCHAIN}),
    ("POST", "/api/accounts/test"): refused(ONLY_PROVISIONED, {"draft": {"email": "new@example.test",
                                                                         "host": "imap.example.test"}}),
    ("POST", "/api/accounts/edit"): refused(PROVISIONED_REFUSED, {"email": ADA, "credential": KEYCHAIN}),
    ("POST", "/api/accounts/delete"): refused(PROVISIONED_KEPT, {"email": ADA}),
    ("POST", "/api/accounts/trust-cert"): ALLOWED,
    ("GET", "/api/accounts/bridge-password"): ALLOWED,
    ("POST", "/api/accounts/bridge-password"): refused(NO_BRIDGE, {"password": "a-password-0000"}),
    ("POST", "/api/accounts/bridge-password/clear"): refused(NO_BRIDGE, {}),
    ("POST", "/api/sync-retry-account"): ALLOWED,
    # AI: the install's key, read and never kept here; no model on the server is looked for (`local_models`).
    ("GET", "/api/ai/key"): ALLOWED,
    ("POST", "/api/ai/key"): refused(INSTALL_KEYS, {"provider": "anthropic", "key": "sk-ant-test-0000"}),
    ("POST", "/api/ai/key/clear"): refused(INSTALL_KEYS, {"provider": "anthropic"}),
    ("GET", "/api/ai/local"): ALLOWED, ("GET", "/api/ai/models"): ALLOWED, ("GET", "/api/ai/spending"): ALLOWED,
    ("GET", "/api/ai/draft-ahead"): ALLOWED, ("POST", "/api/ai/ask"): ALLOWED, ("POST", "/api/ai/do-confirm"): ALLOWED,
    ("POST", "/api/ai/do-plan"): ALLOWED, ("POST", "/api/ai/draft-reply"): ALLOWED, ("POST", "/api/ai/extract"): ALLOWED,
    ("POST", "/api/ai/rewrite"): ALLOWED, ("POST", "/api/ai/summarize"): ALLOWED,
    ("GET", "/api/briefing"): ALLOWED, ("POST", "/api/briefing"): ALLOWED, ("POST", "/api/briefing/refresh"): ALLOWED,
    ("GET", "/api/briefing/since"): ALLOWED, ("POST", "/api/briefing/since"): ALLOWED,
    ("GET", "/api/review"): ALLOWED, ("POST", "/api/review"): ALLOWED, ("POST", "/api/review/refresh"): ALLOWED,
    ("POST", "/api/cleanup/rationale"): ALLOWED, ("POST", "/api/screener/suggest"): ALLOWED,
    ("POST", "/api/contact/summary"): ALLOWED,
    # An export: the mail as a zip, never the database, whose key is the install's to derive.
    ("GET", "/api/export"): refused(NO_SNAPSHOT), ("GET", "/api/export/archive"): ALLOWED,
    ("GET", "/api/export/plan"): ALLOWED,
    # Programs that read mail: let in from the Mac app alone, and never by what a page asks.
    ("GET", "/api/programs"): absent(NO_PROGRAMS),
    ("POST", "/api/programs/add"): absent(NO_PROGRAMS, {"name": "watcher", "accounts": [ADA]}),
    ("POST", "/api/programs/allow"): absent(NO_PROGRAMS, {"name": "watcher", "drafts": True}),
    ("GET", "/api/programs/changes"): absent(NO_PROGRAMS),
    ("POST", "/api/programs/changes/undo"): absent(NO_PROGRAMS, {"id": 1}),
    ("POST", "/api/programs/door"): absent(NO_PROGRAMS, {"on": True}),
    ("POST", "/api/programs/revoke"): absent(NO_PROGRAMS, {"name": "watcher"}),
    # The shell itself.
    ("GET", "/api/shell"): ALLOWED,
    # The health check: the front's, on loopback, with no session (test_http_healthz.py).
    ("GET", "/healthz"): ALLOWED,
    # The rest is their mail, as on the desktop.
    **{(method, path): ALLOWED for method, path in [
        ("POST", "/api/archive"), ("GET", "/api/audit"), ("POST", "/api/bulk/file"), ("POST", "/api/bulk/move"),
        ("POST", "/api/calendar/event"), ("POST", "/api/command/file"), ("POST", "/api/command/flag"),
        ("POST", "/api/command/move"), ("POST", "/api/command/snooze"), ("POST", "/api/command/unsnooze"),
        ("POST", "/api/command/discard_change"), ("POST", "/api/command/dismiss_follow_up"), ("POST", "/api/command/mute"),
        ("POST", "/api/command/reply_later"), ("POST", "/api/command/retry_change"), ("POST", "/api/command/undo"),
        ("POST", "/api/command/unmute"),
        ("POST", "/api/cleanup/batch"), ("POST", "/api/cleanup/batch/preview"),
        ("POST", "/api/cleanup/execute"), ("GET", "/api/cleanup/sender"), ("GET", "/api/cleanup/senders"),
        ("POST", "/api/compose/preview"), ("GET", "/api/contact"), ("GET", "/api/contacts"),
        ("POST", "/api/contacts/known"), ("GET", "/api/debug/ai"), ("GET", "/api/debug/health"),
        ("GET", "/api/debug/jobs"), ("GET", "/api/debug/pool"), ("GET", "/api/digest"), ("GET", "/api/documents"),
        ("POST", "/api/draft"), ("POST", "/api/draft/resume"), ("GET", "/api/events"), ("POST", "/api/filters"),
        ("POST", "/api/flag"), ("GET", "/api/folders"), ("GET", "/api/folders/across"), ("POST", "/api/folders/create"),
        ("POST", "/api/folders/delete"), ("POST", "/api/folders/rename"), ("POST", "/api/followups/dismiss"),
        ("GET", "/api/inboxes"), ("POST", "/api/invite/rsvp"), ("POST", "/api/junk"), ("GET", "/api/labels"),
        ("GET", "/api/message/attachment"), ("GET", "/api/message/attachment/preview.html"),
        ("GET", "/api/message/body"), ("GET", "/api/message/body.html"), ("GET", "/api/message/row"),
        ("GET", "/api/messages"), ("POST", "/api/move"), ("POST", "/api/mute"), ("GET", "/api/outbox"),
        ("POST", "/api/outbox/cancel"), ("POST", "/api/outbox/retry"), ("POST", "/api/outbox/sendnow"),
        ("GET", "/api/pending"), ("POST", "/api/pending/discard"), ("POST", "/api/pending/retry"),
        ("POST", "/api/places"), ("GET", "/api/preferences"), ("POST", "/api/preferences"),
        ("POST", "/api/preferences/import"), ("POST", "/api/reconcile"), ("POST", "/api/refresh"),
        ("POST", "/api/replylater"), ("GET", "/api/rules"), ("POST", "/api/rules"), ("GET", "/api/rules/expiry"),
        ("GET", "/api/screener"), ("GET", "/api/search"), ("POST", "/api/seen"), ("POST", "/api/send"),
        ("GET", "/api/sender/images"), ("POST", "/api/sender/images"), ("GET", "/api/snippets"),
        ("POST", "/api/snippets"), ("POST", "/api/snooze"), ("GET", "/api/snooze/presets"), ("GET", "/api/stats"),
        ("GET", "/api/suggest"), ("POST", "/api/sweep"), ("GET", "/api/tasks"), ("POST", "/api/tasks"),
        ("POST", "/api/tasks/done"), ("POST", "/api/tasks/remove"), ("GET", "/api/thread"),
        ("POST", "/api/thread/archive"), ("POST", "/api/thread/move"), ("POST", "/api/thread/trash"),
        ("GET", "/api/tidy"), ("POST", "/api/tidy/undo"), ("POST", "/api/trash"), ("POST", "/api/undo"),
        ("POST", "/api/unmute"), ("POST", "/api/unsnooze"), ("GET", "/api/upcoming"), ("POST", "/api/view/close"),
        ("POST", "/api/view/changed"), ("POST", "/api/view/open"), ("POST", "/api/view/visible"), ("GET", "/api/views"),
        ("POST", "/api/views"),
        ("GET", "/api/waiting-on-others")]},
}
# What each refusal's words are, to tell an allowed route's answer from one of them.
SHELL_WORDS = {words for answer in WEBMAIL.values() if answer != ALLOWED for words in [answer[1]]}
# A GET asked with nothing in its query, to show it isn't refused: not the event stream, which never ends.
STREAMS = {"/api/events"}


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        server.sign_in(ADA)
        yield server


def test_every_route_says_what_it_answers_in_the_webmail():
    routes = {(method, path) for method, path, _ in route_tables.every_route()}
    assert sorted(routes - set(WEBMAIL)) == [], "say in WEBMAIL what a webmail person gets of each new route"
    assert sorted(set(WEBMAIL) - routes) == [], "WEBMAIL names a route the schema document doesn't"


def test_each_refusal_is_the_use_cases_in_its_own_words(webmail):
    for (method, path), answer in WEBMAIL.items():
        if answer == ALLOWED:
            continue
        kind, words, body = answer
        said = problems.refused(words) if kind == "refused" else problems.not_found(words)
        r = webmail.get(path) if method == "GET" else webmail.post(path, body)
        assert (r.status, r.json) == (said["status"], said), (method, path, r.status, r.body)
    # Nothing was added, kept or taken out: their mailbox is there as it was.
    listed = webmail.get("/api/accounts").json["accounts"]
    assert [(a["email"], a["type"], a["credential"]["style"]) for a in listed] == [(ADA, "install", "session")]


def test_an_allowed_get_is_not_refused_for_the_shell(webmail):
    for (method, path), answer in WEBMAIL.items():
        if answer != ALLOWED or method != "GET" or path in STREAMS:
            continue
        r = webmail.get(route_tables.concrete(path))
        said = r.json.get("detail") if r.status == 400 and isinstance(r.json, dict) else None
        assert said not in SHELL_WORDS and r.status < 500, (path, r.status, r.body)


def test_no_model_on_the_server_is_looked_for(webmail):
    assert webmail.get("/api/ai/local").json == {"ok": True, "servers": []}

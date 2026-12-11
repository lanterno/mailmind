"""The closed sets a request may name and the limits the page holds a person to: each declared once on the server, in the constant
its use case checks against, and reaching the page from there (the OpenAPI document, mailmind/http/page_limits.py), so the page
keeps no copy of its own.
"""

import pytest

import problems
import route_tables


# ── a value outside its set ──────────────────────────────────────────────────────────────────────────────────────────


@pytest.mark.parametrize("path, body", [
    ("/api/snooze", {"key": 1, "folder": "INBOX", "preset": "someday"}),
    ("/api/snooze", {"key": 1, "folder": "INBOX", "preset": ""}),
    ("/api/ai/draft-reply", {"key": 1, "tone": "sarcastic"}),
    ("/api/ai/rewrite", {"text": "hello", "op": "summarize"}),
    ("/api/bulk/file", {"verb": "move", "rows": [{"key": 1, "folder": "INBOX"}]}),
    ("/api/flag", {"key": 1, "folder": "INBOX", "flag": "deleted"}),
    ("/api/command/file", {"verb": "move", "rows": [{"key": 1, "folder": "INBOX", "uid": 1}]}),
    ("/api/command/flag", {"key": 1, "folder": "INBOX", "uid": 1, "flag": "deleted", "on": True}),
    ("/api/command/snooze", {"copies": [{"key": 1, "folder": "INBOX", "uid": 1}], "preset": "someday"}),
    ("/api/rules", {"token": "news@loom.example.test", "verdict": "maybe"}),
    ("/api/cleanup/execute", {"from_addr": "news@loom.example.test", "block_scope": "everyone"}),
    ("/api/invite/rsvp", {"key": 1, "decision": "Accept"}),
    ("/api/send", {"account": "ada@example.test", "mode": "draft", "to": "bea@example.test", "text": "hi"}),
    ("/api/draft", {"account": "ada@example.test", "mode": "draft", "text": "hi"}),
    ("/api/views", {"verb": "rename", "id": "x"}),
    ("/api/snippets", {"verb": "rename", "trigger": "x"}),
])
def test_a_value_outside_its_set_is_the_schemas_400(app, path, body):
    r = app.post(path, body)
    assert (r.status, r.json) == (400, problems.BAD_REQUEST)


@pytest.mark.parametrize("path, body, said", [
    ("/api/ai/rewrite", {"text": "hello"}, "unknown op"),
    ("/api/rules", {"token": "news@loom.example.test"}, "verdict must be keep|block|remove|expire"),
    ("/api/views", {"name": "x", "q": "from:x"}, "verb must be create|delete"),
    ("/api/snippets", {"trigger": "x", "text": "y"}, "verb must be save|delete"),
])
def test_one_left_out_is_still_the_use_cases_to_word(app, path, body, said):
    r = app.post(path, body)
    assert (r.status, r.json) == (400, problems.refused(said))


# ── the shell's sets ─────────────────────────────────────────────────────────────────────────────────────────────────


def enum(name):
    return route_tables.document()["components"]["schemas"][name]["enum"]


def test_the_shells_account_types_and_credential_styles_are_the_documents(app):
    shell = app.get("/api/shell").json
    assert set(shell["account_types"]) <= set(enum("AccountType"))
    assert set(shell["credential_styles"]) <= set(enum("CredentialStyle"))
    # What the desktop doesn't offer is the webmail's own, which only a sign-in writes (and GentleMail off macOS).
    assert set(enum("AccountType")) - set(shell["account_types"]) <= {"install", "gentlemail"}
    assert "install" not in shell["account_types"]
    assert set(enum("CredentialStyle")) - set(shell["credential_styles"]) == {"session"}


@pytest.mark.parametrize("body, said", [
    ({"email": "new@example.test", "type": "install", "credential": {"style": "keychain", "value": "pw-0000"}},
     "the install's mailbox is set up when you sign in, and can't be added by hand"),
    ({"email": "new@example.test", "type": "imap", "host": "imap.example.test", "credential": {"style": "session"}},
     "a sign-in credential is the install's own, set when you sign in"),
])
def test_the_webmails_own_type_and_style_are_refused_from_a_request(app, body, said):
    r = app.post("/api/accounts/add", body)
    assert (r.status, r.json) == (400, problems.refused(said))
    assert "new@example.test" not in {a["email"] for a in app.get("/api/accounts").json["accounts"]}

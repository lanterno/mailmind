"""An AI provider's key a person wrote at the top of mailmind.config.json itself, over HTTP. The file never holds a secret,
so MailMind never uses a key written there, as it never uses a password: AI says why it is off (`key-in-file`, not that
there is no key), the keys Settings lists leave it out, the log says so once as the server starts, by a count, and no
answer or log line holds what was written. Kept in Settings, it goes to the Keychain and from the file.
"""
import json

import pytest

WRITTEN = "sk-ant-written-in-the-file-7Qp2Xz"     # where it should never be: nothing may show it

WAYS = pytest.mark.parametrize("named", [WRITTEN, {"plain": WRITTEN}], ids=["as a bare string", "as a plain credential"])


def config(world):
    return world.dir / "mailmind.config.json"


def write_it(app, world, named):
    with app.stopped():
        written = json.loads(config(world).read_text())
        written["anthropic_api_key"] = named
        config(world).write_text(json.dumps(written))


def status(app):
    return app.get("/api/digest").json["ai"]


def log(app):
    with open(app.log_path, encoding="utf-8", errors="replace") as lines:
        return lines.read()


@WAYS
def test_a_key_written_in_the_file_is_never_used_and_ai_says_why(app, world, named):
    before = len(log(app))
    write_it(app, world, named)
    assert app.post("/api/preferences", {"ai_enabled": True}).status == 200
    ai = status(app)
    assert (ai["engine"], ai["provider"], ai["off"]) == ("none", "anthropic", "key-in-file")
    assert app.get("/api/ai/key").json == {"ok": True, "kept": []}

    answers = [app.get(path).json for path in ("/api/digest", "/api/ai/key", "/api/preferences")]
    assert not any(WRITTEN in json.dumps(answer) for answer in answers)
    since = log(app)[before:]
    assert WRITTEN not in since
    # Said once as the server starts, by how many keys and no more.
    assert since.count("mailmind.config.json holds 1 AI provider's API key(s) itself") == 1


@WAYS
def test_kept_in_settings_it_goes_to_the_keychain_and_from_the_file(app, world, fake_keychain, named):
    write_it(app, world, named)
    kept = app.post("/api/ai/key", {"provider": "anthropic", "key": "sk-ant-api03-typed-in-settings"})
    assert (kept.status, kept.json) == (200, {"ok": True, "kept": ["anthropic"]})
    assert WRITTEN not in config(world).read_text()
    assert fake_keychain.items()["anthropic-api-key"] == "sk-ant-api03-typed-in-settings"
    assert app.post("/api/preferences", {"ai_enabled": True}).status == 200
    assert status(app)["off"] is None

"""What mm-stalwart's directory (core/crates/mm-stalwart/src/directory.rs) reads of the people of an install, pinned
against the real Stalwart `just test-stalwart` starts: the read-only API key walks the accounts a page at a time with
the total counted, and reads each page in the same request; a person's roles, their permissions when they are
disabled, their quota; and the `sub` Stalwart's tokens name, which is the account's id read as a number.

The Rust tests (core/crates/mm-stalwart/tests/directory.rs) walk recorded answers of these shapes; these tests say the
shapes are Stalwart's.
"""
import secrets

import pytest

import stalwart as sw

pytestmark = pytest.mark.stalwart

# What directory.rs asks: the query and the get of its ids in one request, with these properties.
PROPERTIES = ["@type", "emailAddress", "roles", "permissions", "usedDiskQuota", "quotas"]
ALPHABET = "abcdefghijklmnopqrstuvwxyz792013"


def sub_of(account_id):
    """directory.rs's `sub_of`: the id's letters as base-32 digits, the most significant first."""
    number = 0
    for letter in account_id:
        number = number * 32 + ALPHABET.index(letter)
    return str(number)


def page(stalwart, position, limit):
    status, answer = stalwart.jmap(stalwart.as_api_key(), [
        ["x:Account/query", {"position": position, "limit": limit, "calculateTotal": True}, "q"],
        ["x:Account/get", {"#ids": {"resultOf": "q", "name": "x:Account/query", "path": "/ids"},
                           "properties": PROPERTIES}, "g"]])
    assert status == 200, answer
    (q_name, query, _), (g_name, got, _) = answer["methodResponses"]
    assert (q_name, g_name) == ("x:Account/query", "x:Account/get"), answer
    return query, got


def walk(stalwart, limit):
    """Every account, as directory.rs walks them: by `{id: account}`, with the total the first page counted."""
    accounts, position, total = {}, 0, None
    while total is None or position < total:
        query, got = page(stalwart, position, limit)
        total = query["total"] if total is None else total
        assert query["total"] == total
        assert len(query["ids"]) == min(limit, total - position)
        assert {a["id"] for a in got["list"]} == set(query["ids"]) and not got["notFound"]
        accounts.update({a["id"]: a for a in got["list"]})
        position += len(query["ids"])
    assert len(accounts) == total
    return accounts


def by_email(accounts, name):
    return next(a for a in accounts.values() if a.get("emailAddress") == sw.address(name))


def new_person(stalwart, prefix="dir"):
    name = f"{prefix}{secrets.token_hex(3)}"
    secret = f"Granite-{secrets.token_hex(6)}-Harbour"
    stalwart.create_account(name, secret)
    return name, secret


def test_the_api_key_walks_every_account_a_page_at_a_time_and_reads_each_page_in_the_same_request(stalwart):
    accounts = walk(stalwart, limit=2)
    assert walk(stalwart, limit=100) == accounts
    for account in accounts.values():
        assert account["@type"] in ("User", "Group"), account
        if account["@type"] == "User":
            assert set(PROPERTIES) | {"id"} == set(account), account
            assert isinstance(account["usedDiskQuota"], int)


def test_only_the_admin_holds_the_built_in_admin_role(stalwart):
    accounts = walk(stalwart, limit=100)
    admin, _ = stalwart.admin()
    assert by_email(accounts, admin)["roles"] == {"@type": "Admin"}
    assert by_email(accounts, "ada")["roles"] == {"@type": "User"}


def test_a_person_given_account_permissions_alone_keeps_the_user_role(stalwart):
    name, _ = new_person(stalwart)
    (_, answer, _), = stalwart.admin_jmap([["x:Account/set", {"update": {stalwart.account_id(name): {
        "permissions": {"@type": "Merge", "enabledPermissions": {"sysAccountGet": True, "sysAccountQuery": True}}}}},
        "u"]])
    assert not answer.get("notUpdated"), answer
    found = by_email(walk(stalwart, limit=100), name)
    assert found["roles"] == {"@type": "User"}
    assert found["permissions"]["@type"] == "Merge"
    assert found["permissions"]["enabledPermissions"] == {"sysAccountGet": True, "sysAccountQuery": True}


def test_a_disabled_person_has_authenticate_taken_away(stalwart):
    name, _ = new_person(stalwart)
    assert by_email(walk(stalwart, limit=100), name)["permissions"] == {"@type": "Inherit"}
    stalwart.set_disabled(name, True)
    permissions = by_email(walk(stalwart, limit=100), name)["permissions"]
    assert permissions["@type"] == "Merge"
    assert permissions["disabledPermissions"] == {"authenticate": True}
    stalwart.set_disabled(name, False)
    assert by_email(walk(stalwart, limit=100), name)["permissions"] == {"@type": "Inherit"}


def test_a_quota_of_its_own_is_max_disk_quota(stalwart):
    name, _ = new_person(stalwart)
    assert by_email(walk(stalwart, limit=100), name)["quotas"] == {}
    (_, answer, _), = stalwart.admin_jmap([["x:Account/set", {"update": {stalwart.account_id(name): {
        "quotas": {"maxDiskQuota": 104857600}}}}, "u"]])
    assert not answer.get("notUpdated"), answer
    assert by_email(walk(stalwart, limit=100), name)["quotas"] == {"maxDiskQuota": 104857600}


def test_the_sub_a_token_names_is_the_account_id_read_as_a_number(stalwart):
    # Enough people that the newest one's id takes two letters, so the order of its digits shows.
    domain = stalwart.domain_id()
    made = {}
    while True:
        name, secret = f"many{secrets.token_hex(3)}", f"Granite-{secrets.token_hex(6)}-Harbour"
        (_, answer, _), = stalwart.admin_jmap([["x:Account/set", {"create": {"a": {
            "@type": "User", "name": name, "domainId": domain,
            "credentials": {"0": {"@type": "Password", "secret": secret}}}}}, "a"]])
        account_id = answer["created"]["a"]["id"]
        made[account_id] = (name, secret)
        if len(account_id) >= 2 and len(set(account_id)) >= 2:
            break
        assert len(made) < 80, made.keys()
    first = next(iter(made))
    for account_id in (first, account_id):
        name, secret = made[account_id]
        token = stalwart.sign_in(name, secret)
        _, claims = sw.jwt_parts(token["id_token"])
        assert claims["sub"] == sub_of(account_id), (account_id, claims["sub"])

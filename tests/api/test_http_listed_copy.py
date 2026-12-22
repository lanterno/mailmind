"""One message's row as its folder lists it, over HTTP (`mm_app::FindRow`, #90): by the account, the folder and its
uid there, or its key where the uid isn't known, from what is stored alone, so a shell shows a message it didn't come
to from a list (a notification, a move's Undo) without reading the folder a page at a time. A folder that lists none
of it says not found, and a request that names no account, or neither uid nor key, is refused."""
import pytest

from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
ARCHIVED = "ada-archive-01-old-thread.eml"
CLIENT = "bea-clients-01-harbor.eml"


@pytest.mark.parametrize("name", [RECEIPT, ARCHIVED, CLIENT])
def test_a_messages_row_is_the_one_its_folder_lists_by_its_uid_or_its_key(app, world, name):
    account, folder, uid = world.placed[name]
    key = world.key(name)
    [listed] = [row for row in app.folder(account, folder) if row["key"] == key]
    for by in ({"uid": uid}, {"key": key}, {"uid": uid, "key": key}):
        assert app.row(account, folder, **by).json == listed, by


def test_one_its_folder_doesnt_list_is_not_found(app, world):
    account, folder, uid = world.placed[RECEIPT]
    assert app.row(account, folder, uid=uid + 1000).status == 404
    assert app.row(account, "Archive", uid=uid).status == 404               # another folder's uid
    assert app.row(w.BEA, folder, uid=uid).status == 404                    # another account's
    assert app.row(account, folder, uid=uid, key=world.key(ARCHIVED)).status == 404
    assert app.snooze(world.copy(RECEIPT), preset="tomorrow").status == 200
    assert app.row(account, folder, uid=uid).status == 404                  # snoozed: its list hides it


def test_a_message_filed_is_found_under_the_folder_and_uid_it_has_there(app, world):
    assert app.file("archive", world.copy(RECEIPT)).status == 200
    app.settle()
    [(_, folder, uid, _)] = world.where(RECEIPT)["server"]
    assert app.row(w.ADA, folder, uid=uid).json["key"] == world.key(RECEIPT)


@pytest.mark.parametrize("account, by", [(w.ADA, {}), ("", {"uid": 1}), (None, {"uid": 1}),
                                         (w.ADA, {"uid": "seven"}), (w.ADA, {"uid": 1, "pk": 1})])
def test_one_that_names_no_account_or_no_message_is_refused(app, account, by):
    r = app.row(account, "INBOX", **by)
    assert (r.status, r.json["type"]) == (400, "/problems/refused")

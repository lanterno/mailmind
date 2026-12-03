"""The senders whose images load without asking: what names one, what is read back of those kept, how the database keeps
them and the use case. Their route is tests/integration/mailbox/test_image_senders.py's, and what a server answers of them
tests/api/test_http_sender_images.py's."""
import json

import pytest

from at_once import HeldAfterItsRead, overlap
from mailmind.kernel.errors import Refused
from mailmind.mailbox.adapters import image_senders_store
from mailmind.mailbox.application.image_senders import NOT_AN_ADDRESS, ImageSenders
from mailmind.mailbox.domain import image_senders
from mailmind.platform.db.uow import UnitOfWork

LIN, NOOR = "lin@example.test", "noor@studio.example.test"
LONGEST = "a" * (image_senders.MAX_ADDRESS - len("@example.test")) + "@example.test"      # an address may run this long


class Counted:
    """The store, counting its writes."""
    def __init__(self):
        self.writes = 0

    def read(self, c):
        return image_senders_store.read(c)

    def write(self, c, addresses):
        image_senders_store.write(c, addresses)
        self.writes += 1


def kept():
    """The image_senders document as the database holds it: its text, and its version."""
    with UnitOfWork().read() as c:
        row = c.execute("SELECT body, version FROM documents WHERE name='image_senders'").fetchone()
    return None if row is None else (row["body"], row["version"])


def put(text):
    """`text` as the image_senders document."""
    with UnitOfWork().write() as c:
        c.execute("INSERT INTO documents(name, body, changed_at) VALUES('image_senders', ?, '2026-11-11T00:00:00+00:00')", (text,))


def use(store=image_senders_store):
    return ImageSenders(UnitOfWork(), store)


# ── what names a sender ───────────────────────────────────────────────────────────────────────────────────────────────


@pytest.mark.parametrize("typed, address", [
    (LIN, LIN), ("  Lin@Example.TEST \n", LIN), ("LIN@EXAMPLE.TEST", LIN), ("root@localhost", "root@localhost"),
    ("lin+fabric@example.test", "lin+fabric@example.test"), ("o'neil@example.test", "o'neil@example.test"),
    ("Zoë@Example.test", "zoë@example.test"), (LONGEST.upper(), LONGEST),
])
def test_an_address_reads_however_it_was_typed(typed, address):
    assert image_senders.address_of(typed) == address


@pytest.mark.parametrize("typed", [
    "", " ", "lin", "example.test", "@example.test", "lin@", "lin@@example.test", "lin@example.test, noor@example.test",
    "Lin Mori <lin@example.test>", "<lin@example.test>", "lin @example.test", "lin@exam ple.test", "lin@example..test",
    "lin@.example.test", "lin@example.test.", "lin@example.test;", "\"lin\"@example.test", "lin\x00@example.test",
    "lin@example.test\x7f", "lin\u00a0mori@example.test", "a" + LONGEST, None, 5, True, [LIN], {"address": LIN},
])
def test_what_isnt_one_address_names_none(typed):
    assert image_senders.address_of(typed) is None


# ── those kept ────────────────────────────────────────────────────────────────────────────────────────────────────────


@pytest.mark.parametrize("raw", [None, 5, "lin@example.test", {"lin@example.test": True}, [None, 5, "lin", [], {}, "a@b c"]])
def test_what_isnt_an_address_is_left_out_of_what_was_kept(raw):
    assert image_senders.clean(raw) == []


def test_what_was_kept_is_read_in_order_and_once_each():
    assert image_senders.clean([NOOR, " LIN@example.test", LIN, 5, "nobody"]) == [LIN, NOOR]


@pytest.mark.parametrize("from_addr, may", [
    (LIN, True), ("Lin@Example.Test", True), ("  lin@example.test  ", True), (NOOR, False), ("lin@example.test.evil.test", False),
    ("mallory+lin@example.test", False), ("", False), ("   ", False), (None, False),
])
def test_a_sender_may_load_images_only_if_its_own_address_is_kept(from_addr, may):
    assert image_senders.allowed([LIN], from_addr) is may


def test_nobody_may_when_none_is_kept():
    assert image_senders.allowed([], LIN) is False and image_senders.allowed([], None) is False


def test_a_change_gives_those_kept_in_order_or_says_it_changes_nothing():
    assert image_senders.changed([], NOOR, True) == [NOOR]
    assert image_senders.changed([NOOR], LIN, True) == [LIN, NOOR]
    assert image_senders.changed([LIN, NOOR], LIN, False) == [NOOR]
    assert image_senders.changed([LIN], LIN, True) is None
    assert image_senders.changed([LIN], NOOR, False) is None
    assert image_senders.changed([], LIN, False) is None


# ── the store ─────────────────────────────────────────────────────────────────────────────────────────────────────────


def test_the_database_keeps_them_as_a_sorted_list_of_addresses_in_lowercase(data_dir):
    use().change({"address": NOOR, "allow": True})
    use().change({"address": " Lin@Example.TEST ", "allow": True})
    body, version = kept()
    assert json.loads(body) == [LIN, NOOR] and version == 2
    assert not list(data_dir.glob("*image*"))                # in the database, and in no file beside it


def test_none_kept_or_what_wont_read_allows_nobody(data_dir):
    assert use().allowed(LIN) is False and kept() is None
    put("{not json \xff")
    assert use().allowed(LIN) is False
    assert use().change({"address": LIN, "allow": True}) == {"ok": True, "address": LIN, "allow": True}
    assert use().allowed(LIN) is True and json.loads(kept()[0]) == [LIN]


def test_what_was_kept_by_hand_is_read_as_far_as_it_holds_addresses(data_dir):
    put(json.dumps(["LIN@example.test", "not one", 7]))
    assert use().allowed(LIN) is True and use().allowed(NOOR) is False
    use().change({"address": NOOR, "allow": True})
    assert json.loads(kept()[0]) == [LIN, NOOR]


def test_a_change_that_fails_on_its_way_leaves_what_was_kept(data_dir):
    use().change({"address": LIN, "allow": True})

    class Full:
        read = staticmethod(image_senders_store.read)

        @staticmethod
        def write(c, addresses):
            image_senders_store.write(c, addresses)
            raise OSError(28, "No space left on device")

    with pytest.raises(OSError):
        use(Full).change({"address": NOOR, "allow": True})
    assert json.loads(kept()[0]) == [LIN] and kept()[1] == 1


# ── the use case ──────────────────────────────────────────────────────────────────────────────────────────────────────


def test_allowed_a_sender_may_and_let_go_it_may_not(data_dir):
    assert use().change({"address": "Lin@Example.test", "allow": True}) == {"ok": True, "address": LIN, "allow": True}
    assert use().allowed(LIN) is True and use().allowed("LIN@EXAMPLE.TEST") is True and use().allowed(NOOR) is False
    assert use().change({"address": " LIN@example.test", "allow": False}) == {"ok": True, "address": LIN, "allow": False}
    assert use().allowed(LIN) is False and json.loads(kept()[0]) == []


def test_saying_the_same_again_answers_the_same_and_writes_nothing(data_dir):
    store = Counted()
    assert use(store).change({"address": LIN, "allow": False}) == {"ok": True, "address": LIN, "allow": False}
    assert store.writes == 0 and kept() is None
    first = use(store).change({"address": LIN, "allow": True})
    assert use(store).change({"address": LIN, "allow": True}) == first
    assert store.writes == 1 and kept()[1] == 1


def test_a_message_with_no_sender_asks_nothing_of_the_store(data_dir):
    class Unread:
        def read(self, c):
            raise AssertionError("read for no sender")

    assert use(Unread()).allowed(None) is False and use(Unread()).allowed("") is False


@pytest.mark.parametrize("address", ["lin", "example.test", "Lin Mori <lin@example.test>", "lin@example.test, noor@example.test",
                                     "", None, 5])
@pytest.mark.parametrize("allow", [True, False])
def test_what_isnt_an_address_is_refused_and_nothing_is_written(data_dir, address, allow):
    use().change({"address": LIN, "allow": True})
    store = Counted()
    with pytest.raises(Refused) as e:
        use(store).change({"address": address, "allow": allow})
    assert str(e.value) == NOT_AN_ADDRESS == "Images are always shown for one address, such as name@example.com."
    assert store.writes == 0 and json.loads(kept()[0]) == [LIN]


def test_no_address_at_all_is_refused_in_the_same_words(data_dir):
    with pytest.raises(Refused) as e:
        use().change({"allow": True})
    assert str(e.value) == NOT_AN_ADDRESS


@pytest.mark.parametrize("body", [{"address": LIN}, {"address": LIN, "allow": None}, {"address": LIN, "allow": "yes"},
                                  {"address": LIN, "allow": 1}])
def test_without_a_true_or_false_it_is_a_bad_request(data_dir, body):
    with pytest.raises(Refused) as e:
        use().change(body)
    assert str(e.value) == "bad request" and kept() is None


def test_the_words_of_a_refusal_never_hold_what_was_asked(data_dir):
    with pytest.raises(Refused) as e:
        use().change({"address": "heron-quartz not an address", "allow": True})
    assert "heron" not in str(e.value) and e.value.more == {}


def test_two_changes_at_once_both_land(data_dir):
    """Two ImageSenders, as two processes' would be, each keeping a sender while the other does: the first holds after
    its read until the second has read too or waits for the write lock."""
    held = HeldAfterItsRead(image_senders_store)
    one, other = use(held), use(held)
    overlap(held, lambda: one.change({"address": LIN, "allow": True}), lambda: other.change({"address": NOOR, "allow": True}))
    assert json.loads(kept()[0]) == [LIN, NOOR]


def test_an_allow_and_a_letting_go_at_once_both_land(data_dir):
    use().change({"address": LIN, "allow": True})
    held = HeldAfterItsRead(image_senders_store)
    one, other = use(held), use(held)
    overlap(held, lambda: one.change({"address": NOOR, "allow": True}), lambda: other.change({"address": LIN, "allow": False}))
    assert json.loads(kept()[0]) == [NOOR]

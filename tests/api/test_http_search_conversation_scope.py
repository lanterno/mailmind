"""A search can be held to one conversation: "this conversation only", beside the choice of this account or all of
them."""
import pytest

from contract import keys
from fixtures import world as w

LUNCH = ("ada-inbox-01-lunch.eml", "ada-inbox-02-lunch-confirm.eml")
REPLY = "ada-sent-01-lunch-reply.eml"
QUILT = "ada-inbox-11-html-cid.eml"             # Lin's too, but another conversation


@pytest.fixture
def lunch(world):
    return world.row(LUNCH[0])["thread_id"]


def test_it_finds_only_that_conversation(app, world, lunch):
    inside = app.search("from:lin", account=w.ADA, thread=lunch)
    assert set(keys(inside)) == {world.key(name) for name in LUNCH}
    everywhere = keys(app.search("from:lin", account=w.ADA))
    assert {*keys(inside), world.key(QUILT)} < set(everywhere)


def test_it_still_searches_inside_it(app, lunch):
    assert app.search("nosuchwordanywhere", account=w.ADA, thread=lunch) == []


def test_it_stays_in_its_account(app, lunch):
    assert app.search("from:lin", account=w.BEA, thread=lunch) == []


def test_an_operator_only_search_is_held_to_it_too(app, world, lunch):
    assert set(keys(app.search("in:INBOX", account=w.ADA, thread=lunch))) == {world.key(name) for name in LUNCH}
    assert keys(app.search("in:Sent", account=w.ADA, thread=lunch)) == [world.key(REPLY)]


def test_a_blank_thread_is_no_scope(app):
    assert keys(app.search("from:lin", thread="")) == keys(app.search("from:lin")) != []

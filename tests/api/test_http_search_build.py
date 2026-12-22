"""The search grammar over the world's mail: what a query that can't be read is answered, and what a negation leaves
out. What each operator finds is pinned in tests/golden/http_get/search_*.json, and how a query is built in
core/crates/mm-discovery.
"""
import problems


def test_a_nul_in_the_query_is_a_bad_query_not_a_server_error(app):
    # FTS5 reads the bound MATCH string only up to the NUL, so it sees an unterminated quote
    r = app.open("search", q="lunch\0quilt")
    assert (r.status, r.json) == (400, problems.refused("bad query"))


def test_a_negation_alone_excludes_what_it_names(app):
    found = app.search("-from:lin")
    assert found and "lin@example.test" not in {row["sender_address"] for row in found}


def test_excluding_a_category_keeps_mail_that_has_none(app):
    assert app.search("in:INBOX -category:info") == app.search("in:INBOX") != []     # nothing is summarized here

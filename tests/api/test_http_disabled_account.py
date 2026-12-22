"""An account turned off (`disabled` in an edit) is left out by every context that names the accounts, as each is told
them by the one adapter (`wiring::KnownAccounts`): the Screener asks nothing of its senders, and a mute of its mail is
refused, while every other account goes on as it was."""
import problems
from fixtures import world as w

CLIENT = "bea-inbox-01-client.eml"        # Bea's
LUNCH = "ada-inbox-01-lunch.eml"          # Ada's


def screened(app, account):
    return app.get(f"/api/screener?account={account}").json["items"]


def test_an_account_turned_off_is_left_out_by_the_screener_and_attention(app, world):
    assert screened(app, w.BEA) and screened(app, w.ADA)
    assert app.post("/api/accounts/edit", {"email": w.BEA, "disabled": True}).json["account"]["disabled"] is True
    assert screened(app, w.BEA) == []
    assert screened(app, w.ADA)
    refused = app.command("mute", world.copy(CLIENT))
    assert (refused.status, refused.json) == (404, problems.not_found("not found"))
    assert app.command("mute", world.copy(LUNCH)).status == 200

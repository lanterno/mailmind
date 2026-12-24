"""The core's contract as a test asks it (`mm_app`, #90): a change to mail is a command, and a list of mail is a view.

`AppClient` takes these in (`Contract`), so a test names a command or a list and never a path. A row is named as the
contract names one: a copy alone (`world.copy(name)`, or any row that holds its key, folder and uid), or with the
conversation it stands for (`whole`). `HeldList` is a list as a shell holds it, taking what its view sends as the page's
listView.ts does.
"""


# A copy no message has.
NOWHERE = {"key": 999999, "folder": "INBOX", "uid": 999999}


def copy_of(row):
    """The copy `row` is, as a request names one: its message's key, its folder and its uid there."""
    return {field: row[field] for field in ("key", "folder", "uid")}


def whole(row):
    """The conversation a list's `row` stands for, as a command names it, by the copy the row shows."""
    return {"copy": copy_of(row), "conversation": {"account": row["account"], "thread_id": row["thread"]}}


def keys(rows):
    """The messages these rows show, by their keys, in the rows' order."""
    return [row["key"] for row in rows]


def named(row):
    """`row` as a command names it: one named already as it is, and any other as its message alone."""
    return row if "copy" in row else {"copy": copy_of(row)}


class Contract:
    """The contract's calls, each answering the `Response` its route gives. It stands on the client's `post`."""

    def command(self, command, *rows, **fields):
        """Any command by its word, about `rows` where it is about any: `command("mute", row)`,
        `command("reply_later", row, on=True)`, `command("retry_change", id=3)`."""
        about = {"rows": [named(row) for row in rows]} if rows else {}
        return self.post("/api/command", {"command": command, **about, **fields})

    def file(self, verb, *rows):
        """Archive, trash or junk these rows."""
        return self.command("file", *rows, verb=verb)

    def move(self, to, *rows):
        """These rows to a folder a person picked."""
        return self.command("move", *rows, to=to)

    def flag(self, flag, *rows, on=True):
        """These rows marked `seen` or `flagged`, or unmarked."""
        return self.command("flag", *rows, flag=flag, on=on)

    def snooze(self, *rows, **when):
        """These rows snoozed until a `preset` or a time (`until`)."""
        return self.command("snooze", *rows, when=when)

    def undo(self, group=None):
        """What a group's command did taken back, or the last thing done."""
        return self.command("undo", **({"group": group} if group else {}))

    def open(self, kind, *, first=0, count=50, keep=None, **named_by):
        """A list opened as a view (`OpenList`): its `kind` and what else names it, the rows shown first, and the row
        open in the reader (`keep`)."""
        shown = {"first": first, "count": count}
        return self.post("/api/view/open", {"list": {"kind": kind, **named_by}, "shown": shown,
                                            **({"keep": named(keep)} if keep else {})})

    def rows(self, kind, **named_by):
        """Every row of a list as it stands now, in its order."""
        held = HeldList(self, kind, **named_by)
        try:
            return held.whole()
        finally:
            held.close()

    def folder(self, account, folder="INBOX", grouped=False):
        """Every row of an account's folder, or with `grouped` one of each conversation."""
        return self.rows("folder", account=account, folder=folder, grouped=grouped)

    def search(self, q, **held_to):
        """Every hit of a search, in every account unless `held_to` names one (`account`, and a `thread` of it), and as
        a lane lists them with `lane` ("feed" or "papertrail")."""
        return self.rows("search", q=q, **held_to)

    def row(self, account, folder, **by):
        """The row a folder lists of one message, by its `uid` there or its `key`."""
        return self.post("/api/view/row", {"account": account, "folder": folder, **by})


class HeldList:
    """A list as a shell holds it: opened as a view, with the rows it was sent, each at its place in the list. A batch
    says which places to keep, which rows moved where, and the rows the shell lacks."""

    def __init__(self, app, kind, *, first=0, count=50, keep=None, **named_by):
        opened = app.open(kind, first=first, count=count, keep=keep, **named_by)
        assert opened.status == 200, opened.json
        self.app, self.view = app, opened.json["view"]
        self.sync, self.counts = opened.json["sync"], opened.json.get("counts")
        self.at, self.total = {}, 0
        self.batch = self._take(opened.json["batch"])

    def _take(self, batch):
        if batch is None:
            return None
        if batch.get("moved") is not None:
            self.at = {run["to"] + i: self.at[run["from"] + i] for run in batch["moved"] for i in range(run["count"])}
        self.at.update(sent(batch))
        held = range(batch["held_first"], batch["held_first"] + batch["held_count"])
        self.at = {place: row for place, row in self.at.items() if place in held}
        assert sorted(self.at) == list(held), "the list lacks a row it is to hold"
        self.total = batch["total"]
        return batch

    def show(self, first, count):
        """Other rows shown: the batch the view sent, none where nothing was lacking."""
        shown = self.app.post("/api/view/show", {"view": self.view, "shown": {"first": first, "count": count}})
        assert shown.status == 200, shown.json
        return self._take(shown.json["batch"])

    def hear(self, keep=None):
        """A change to the list heard: the batch the view sent, none where nothing moved."""
        heard = self.app.post("/api/view/hear", {"view": self.view, **({"keep": named(keep)} if keep else {})})
        assert heard.status == 200, heard.json
        self.counts = heard.json.get("counts", self.counts)
        return self._take(heard.json["batch"])

    @property
    def rows(self):
        """The rows held, in the list's order."""
        return [self.at[place] for place in sorted(self.at)]

    def holds(self, rows):
        """Whether the list is of `rows`, each of those held at its place among them."""
        return self.total == len(rows) and all(row == rows[place] for place, row in self.at.items())

    def whole(self):
        """Every row of the list, read a window at a time. The list holds the last window after."""
        read = dict(self.at)
        while lacking := [place for place in range(self.total) if place not in read]:
            self.show(lacking[0], 100)
            read.update(self.at)
        return [read[place] for place in range(self.total)]

    def close(self):
        assert self.app.post("/api/view/close", {"view": self.view}).status == 200


def sent(batch):
    """The rows a batch carries, by their place in the list."""
    return {run["first"] + i: row for run in batch["ranges"] for i, row in enumerate(run["rows"])}

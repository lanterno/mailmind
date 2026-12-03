"""The senders whose images load without asking, as the `image_senders` document in the database
(mailmind.platform.db.documents): the list of their addresses, in lowercase and in order."""
from mailmind.kernel.row import Connection
from mailmind.platform.db import documents

NAME = "image_senders"


def read(c: Connection) -> object:
    """What is kept, as JSON parses it, or None when nothing is kept yet or it won't parse."""
    return documents.read(c, NAME)


def write(c: Connection, addresses: list[str]) -> None:
    documents.write(c, NAME, addresses)

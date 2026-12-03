"""The senders whose images load without asking, which /api/sender/images changes and a message opened reads."""
from collections.abc import Mapping
from typing import Any

from mailmind.kernel.errors import Refused
from mailmind.mailbox.application.ports import ImageSendersStore
from mailmind.mailbox.domain import image_senders
from mailmind.platform.db.uow import UnitOfWork

# What anything but one address is refused with, which the page and the Mac app show as said.
NOT_AN_ADDRESS = "Images are always shown for one address, such as name@example.com."


class ImageSenders:
    """A change reads those kept, changes them and writes them in one write block, so two at once, from two windows,
    lose neither. It changes only what this Mac keeps, and nothing on a mail server, so a read-only process makes it too."""

    def __init__(self, uow: UnitOfWork, store: ImageSendersStore):
        self._uow = uow
        self._store = store

    def allowed(self, from_addr: str | None) -> bool:
        """Whether a message from `from_addr` may load its images unasked. One with no sender never may."""
        if not from_addr:
            return False
        with self._uow.read() as c:
            return image_senders.allowed(image_senders.clean(self._store.read(c)), from_addr)

    def change(self, b: Mapping[str, Any]) -> dict[str, Any]:
        """What /api/sender/images asked for: `address` among those kept (`allow`) or gone from them, and the address as
        it is kept. Saying the same again changes nothing and answers the same. Raises Refused for what isn't an address."""
        address = image_senders.address_of(b.get("address"))
        if address is None:
            raise Refused(NOT_AN_ADDRESS)
        allow = b.get("allow")
        if not isinstance(allow, bool):
            raise Refused()
        with self._uow.write() as c:
            after = image_senders.changed(image_senders.clean(self._store.read(c)), address, allow)
            if after is not None:
                self._store.write(c, after)
        return {"ok": True, "address": address, "allow": allow}

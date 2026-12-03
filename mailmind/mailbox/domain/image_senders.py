"""The senders whose remote images load without asking: a person says so once for an address, and it is kept. What names
one, what is read back of those kept, and what a change makes of them. A message's body still holds its images back
unless its reader asks: this only says whose it may ask for unprompted. The Rust core's `mm_mailbox::image_senders` says
the same."""
import unicodedata
from collections.abc import Collection

from mailmind.kernel.parsed import is_list

MAX_ADDRESS = 254                                    # the longest an address runs (RFC 5321's path, less its brackets)
_SETS_APART = frozenset('@<>()[],;:"\\')             # what parts an address, or quotes or comments in one


def _plain(part: str) -> bool:
    """Some of an address: not empty, with no space, control character or mark that sets parts apart."""
    return bool(part) and not any(ch.isspace() or unicodedata.category(ch) == "Cc" or ch in _SETS_APART for ch in part)


def address_of(raw: object) -> str | None:
    """The address this names, as it is kept (trimmed, in lowercase), or None for what isn't one address with nothing
    beside it: `name@host`, as a message's sender is stored. Two addresses, a name in brackets or a bare domain is none."""
    if not isinstance(raw, str):
        return None
    address = raw.strip().lower()
    local, at, host = address.rpartition("@")
    if not at or len(address) > MAX_ADDRESS or not _plain(local) or not all(_plain(label) for label in host.split(".")):
        return None
    return address


def clean(raw: object) -> list[str]:
    """The addresses out of whatever was kept, each once and in order. TOTAL: never raises, and drops what isn't one."""
    return sorted({address for address in map(address_of, raw if is_list(raw) else []) if address is not None})


def allowed(kept: Collection[str], from_addr: str | None) -> bool:
    """Whether a message from `from_addr` may load its images unasked: its sender, whatever its case, is among those
    kept. One with no sender never may."""
    return from_addr is not None and from_addr.strip().lower() in kept


def changed(kept: Collection[str], address: str, allow: bool) -> list[str] | None:
    """Those kept with `address` among them (`allow`) or gone from them, in order, or None if that changes nothing."""
    if (address in kept) == allow:
        return None
    return sorted({*kept, address}) if allow else sorted(a for a in kept if a != address)

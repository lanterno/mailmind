"""What the page asks of the Mailbox, and what it answers."""
from typing import Literal

from mailmind.assistant.api import AiOff
from mailmind.http.schemas.common import ACopy, Addressee, Answer, Copy, Failure, Flag, Number, QueryArgs, RequestBody
from mailmind.kernel.ai_provider import AiProvider
from mailmind.mailbox.api import FilingVerb, FlagName

# ── what a request says ──────────────────────────────────────────────────────────────────────────────────────────────


class ListArgs(QueryArgs):
    offset: Number = 0
    limit: Number = 80
    group: str | None = None                # "thread" asks for one row a conversation


class FolderListArgs(ListArgs):
    account: str | None = None              # left out, a view that isn't a folder reads every account
    folder: str = "INBOX"


class FoldersArgs(QueryArgs):
    account: str | None = None              # left out is the route's `account required`


class ThreadArgs(QueryArgs):
    account: str | None = None              # either left out is the use case's `missing account/thread`
    thread_id: str | None = None


class CopyArgs(QueryArgs):
    """A copy of a message, by its key, the folder it is in and its uid there, which tells apart two copies in one folder
    (`mailmind.http.named`)."""
    key: Number
    folder: str
    uid: Number | None = None


class ListedCopyArgs(QueryArgs):
    """One message's row as its folder lists it: by its UID there, or its key where the UID isn't known."""
    account: str | None = None              # left out, or both uid and key, is the use case's refusal
    folder: str = "INBOX"
    uid: Number | None = None
    key: Number | None = None


class CopyBodyArgs(CopyArgs):
    prefetch: str | None = None             # "1" warms the store and shows nothing


class PartArgs(CopyArgs):
    part_id: str


class PreviewArgs(QueryArgs):
    """Text and nothing but, as `CopyDocumentArgs` is: what names no part is the use case's document saying so."""
    key: str = ""
    folder: str = ""
    uid: str = ""
    part_id: str = ""


class CopyDocumentArgs(QueryArgs):
    """Text and nothing but, so nothing here is ever refused: a frame shows what it's sent, and a JSON 400 isn't a document. A
    key, folder and uid that name no copy are the use case's document saying so."""
    key: str = ""
    folder: str = ""
    uid: str = ""
    images: str = "0"


class NamesAPending(RequestBody):
    id: Number                              # going without one is already `bad request`


class MoveBody(ACopy):
    undo_group: str | None = None
    mutation_id: str | None = None


class MoveToBody(MoveBody):
    to: str                                 # a folder of the message's own account, as /api/folders names it


class NewFolderBody(RequestBody):
    account: str | None = None              # either left out is the use case's `account required`
    name: str | None = None                 # as a person typed it: left out is `A folder needs a name.`


class RenameFolderBody(RequestBody):
    account: str | None = None
    folder: str | None = None               # as /api/folders names it
    name: str | None = None                 # its new last part, as a person typed it


class DeleteFolderBody(RequestBody):
    account: str | None = None
    folder: str | None = None
    confirm: Flag | None = None             # a person has said to delete it with its mail, which goes to Trash first


class FlagBody(ACopy):
    flag: FlagName | None = None            # left out it's `flagged`
    on: Flag | None = None                  # left out, it sets
    mutation_id: str | None = None


class SeenBody(ACopy):
    seen: Flag | None = None                # left out, it marks read
    mutation_id: str | None = None


class BulkRow(ACopy):
    whole: Flag | None = None               # the row stands for its conversation in its folder


class BulkFileBody(RequestBody):
    verb: FilingVerb | None = None
    rows: list[BulkRow] | None = None
    undo_group: str | None = None
    mutation_id: str | None = None


class BulkMoveBody(RequestBody):
    to: str                                 # as MoveToBody's: the rows are all of one account
    rows: list[BulkRow] | None = None
    undo_group: str | None = None
    mutation_id: str | None = None


class ReconcileBody(RequestBody):
    account: str | None = "all"
    dry_run: Flag | None = False


class SyncRetryBody(RequestBody):
    account: str | None = None


# ── a message in a list ──────────────────────────────────────────────────────────────────────────────────────────────


class MessageRow(Answer):
    key: int
    folder: str
    uid: int                                # the copy's on the server: two in one folder can share a key
    from_name: str | None
    from_addr: str | None
    sent_to: list[Addressee]                # the first its To, then its Cc, name, each once: whom a row of your own names
    sent_to_more: int                       # and how many more
    subject: str
    when: str
    snippet: str
    seen: bool
    flagged: bool
    has_attach: bool
    is_junk: bool


class _Verdict(Answer):
    """What the AI said of a message, and what that asks of you (`kernel.attention`)."""
    importance: int | None
    needs_you: bool
    reply_worthy: bool
    commitment_worthy: bool
    safe_to_file: bool


class _Listed(MessageRow):
    bucket: str | None
    thread_id: str | None


class FolderRow(_Listed, _Verdict):
    summary: str
    action: str
    category: str | None
    ts: int | None
    account: str
    count: int | None = None                # one row a conversation: how many of it this list holds
    thread_count: int | None = None         # and all of it, every folder's, each message once: what opening it shows


class ListedCopy(Answer):
    ok: Literal[True]
    row: FolderRow                          # as its folder's list gives it, one message alone


class SnoozedRow(_Listed, _Verdict):
    snoozed_until: int
    account: str


class _ThreadRow(_Listed):
    """One row a thread, its latest message."""
    ts: int | None
    count: int
    account: str


class MutedRow(_ThreadRow):
    muted: Literal[True]


class ReplyLaterRow(_ThreadRow):
    replylater: Literal[True]
    waiting_label: str


class WaitingRow(_ThreadRow):
    waiting: Literal[True]
    waiting_label: str
    kind: str
    to: str


class ThreadMessage(MessageRow):
    answered: bool


# ── what the lists answer ────────────────────────────────────────────────────────────────────────────────────────────


class _Page(Answer):
    ok: Literal[True]
    folder: str
    total: int
    offset: int
    has_more: bool


class _OfAnAccount(_Page):
    account: str | None


class Label(Answer):
    name: str
    count: int                              # messages carrying it, each once


class Labels(Answer):
    ok: Literal[True]
    labels: list[Label]


class FolderListing(_OfAnAccount):
    items: list[FolderRow]
    grouped: bool
    syncing: Literal[True] | None = None
    sync_failed: Literal[True] | None = None
    catching_up: Literal[True] | None = None


class SnoozedListing(_OfAnAccount):
    items: list[SnoozedRow]
    snoozed: Literal[True]


class MutedListing(_OfAnAccount):
    items: list[MutedRow]
    muted: Literal[True]


class WaitingListing(_OfAnAccount):
    items: list[WaitingRow]
    waiting: Literal[True]


class ReplyLaterListing(_OfAnAccount):
    items: list[ReplyLaterRow]
    replylater: Literal[True]


class InboxesListing(_Page):
    items: list[FolderRow]
    grouped: bool
    syncing: Literal[True] | None = None


class WaitingOnOthers(Answer):
    ok: Literal[True]
    items: list[WaitingRow]


class Thread(Answer):
    ok: Literal[True]
    account: str
    thread_id: str
    items: list[ThreadMessage]
    count: int
    reply_key: int | None                   # the message a reply answers: its newest


class RailFolder(Answer):
    name: str
    role: str
    unseen: int
    total: int
    takes_filing: bool                      # whether a person may move mail into it
    own_name: str                           # its last part, as a person reads it: what a rename starts from
    changeable: bool                        # whether a person may rename or delete it


class ViewCounts(Answer):
    """How many rows each view that isn't a folder holds."""
    ok: Literal[True]
    snoozed: int
    muted: int
    waiting: int
    replylater: int


class Folders(ViewCounts):
    account: str
    folders: list[RailFolder]


class FoldersRefused(Failure):
    folders: list[RailFolder] | None = None


class FolderChanged(Answer):
    ok: Literal[True]
    folder: str                             # its name now, as /api/folders will name it


class FolderDeleted(Answer):
    ok: Literal[True]
    trashed: int                            # how many messages went to Trash before it went


class FolderHoldsMail(Failure):
    messages: int | None = None             # how many it holds, when that is why it wasn't deleted
    to_trash: bool | None = None            # ... and whether deleting it moves them to Trash: not on Gmail, where they stay
    trashed: int | None = None              # how many went to Trash before the server kept the folder


class PendingChange(Answer):
    id: int
    account: str
    op: str
    folder: str
    dest: str | None
    flags: dict[str, bool] | None
    state: str
    attempts: int
    error: str | None
    subject: str | None
    next_attempt_at: int
    created_at: str


class Pending(Answer):
    items: list[PendingChange]
    waiting: int
    stuck: int


# ── what the page opens on ───────────────────────────────────────────────────────────────────────────────────────────


class DigestItem(_Verdict):
    key: int
    uid: int
    account: str
    kind: str
    alias: str | None
    from_name: str | None
    from_addr: str | None
    sent_to: list[Addressee]
    sent_to_more: int
    subject: str
    when: str
    summary: str | None
    category: str | None
    action: str
    link: str
    bucket: str | None
    seen: bool
    flagged: bool
    has_attach: bool
    thread_id: str | None
    folder: str
    ts: int | None


class DigestStats(Answer):
    total: int
    kept: int
    summarized: int
    verified: int
    needs: int


class AccountSync(Answer):
    health: str
    msg: str
    done: int | None = None                 # while the Inbox's first scan still reads older mail: how many of
    total: int | None = None                # the Inbox's messages it has read, of how many
    trying_again: bool | None = None        # its last sync failed by trouble that doesn't show yet: the next tries again


class SyncState(Answer):
    running: bool
    last: str | None
    result: str


class AiStatus(Answer):
    """`Status.report`: how AI stands, with no call made. `provider` is the one chosen, and `off` why AI is off (None while it
    is on). `model` is what a person's asks go to, and `background_model` what background summaries ask: "" while AI is off.
    `cloud_model` is whether the model chosen for a server on this Mac (a model on this Mac, or a compatible service on
    loopback) runs in a cloud, as Ollama's `-cloud` models do, so mail asked of it leaves this Mac: said whether AI is on
    or off. `summaries_waiting` is how many Inbox messages from the last 30 days wait for a summary, and `summarizing` whether
    the background reads them, now or at its next round, with neither today's limit nor the breaker holding them back: each
    there while AI is on. Until those summaries land, what needs you isn't known."""
    engine: str
    provider: AiProvider
    off: AiOff | None
    model: str
    background_model: str
    cloud_model: bool
    key_from: str
    last_ok: bool | None
    last_ts: int
    last_error: str | None
    spent_today_micros: int | None
    limit_micros: int
    batch_waiting: int | None = None
    summaries_waiting: int | None = None
    summarizing: bool | None = None


class Digest(Answer):
    items: list[DigestItem]
    stats: DigestStats
    accounts: list[str]
    send_accounts: list[str]
    aliases: dict[str, str | None]
    colours: dict[str, int]                 # each account's place among the palette's colours, kept as accounts come and go
    signatures: dict[str, str]
    signature_default: str
    status: dict[str, AccountSync]
    sync: SyncState
    ai: AiStatus
    profile: str
    generated: str


class AccountStats(Answer):
    account: str
    kind: str
    alias: str | None
    in_inbox: int
    by_bucket: dict[str, int]
    junk: int
    keep: int
    sweepable: int                  # the junk a sweep would move now, as stored: read and not starred
    top_senders: dict[str, list[str]]
    error: str | None


class Bucket(Answer):
    name: str
    is_junk: bool


class Totals(Answer):
    in_inbox: int
    junk: int
    keep: int


class Stats(Answer):
    accounts: list[AccountStats]
    buckets: list[Bucket]
    totals: Totals
    generated: str


# ── a message opened ─────────────────────────────────────────────────────────────────────────────────────────────────


class AttachmentPart(Answer):
    part_id: str
    filename: str
    content_type: str
    size: int
    content_id: str | None
    is_inline: int
    travels: bool                       # whether a forward takes it along


class Party(Answer):
    """An organizer or an attendee. An invite with no organizer holds an empty one."""
    name: str | None = None
    email: str | None = None


class Invite(Answer):
    summary: str
    location: str
    description: str
    when: str
    all_day: bool
    start_iso: str
    end_iso: str
    organizer: Party
    attendees: list[Party]
    recurrence: str
    method: str
    status: str
    uid: str
    rrule: str
    exdates: list[str]
    recurrence_id: str
    tzid: str
    sequence: int
    rdates: list[str] | None = None         # only where the text has some
    this_and_future: bool | None = None     # only where RANGE=THISANDFUTURE said so


class SenderFacts(Answer):
    """What the reader says beside a sender's name: what their card opens with."""
    count: int
    replied: int
    first_ago: str | None


class ReplyDraft(Answer):
    """A reply already saved to a message, which Reply opens rather than a second, empty one: its newest."""
    draft_id: int | None                    # MailMind's own: /api/draft/resume opens it by its id, wherever it is now
    in_drafts: Copy | None                  # another app's, by its copy in Drafts: /api/draft/resume opens that copy
    more: int                               # how many other drafts answer the message too


class MessageOpened(Answer):
    ok: Literal[True]
    key: int
    folder: str
    uid: int
    html: str | None
    text: str | None
    has_html: bool
    attachments: list[AttachmentPart]
    invite: Invite | None
    invite_part: str | None
    blocked_images: int
    blocked_css_urls: int
    images_allowed: bool                    # the person said to always show this sender's images: the reader asks for them
    to: str
    cc: str
    date: str
    reply_to: str                           # the bare address a reply goes to, or ""
    from_name: str | None
    from_addr: str | None
    sender: SenderFacts | None              # who they are to you, so the reader needn't ask; None with no address to go by
    subject: str | None
    account: str
    thread_id: str | None
    message_id: str | None
    in_reply_to: str | None
    references: str | None
    draft_id: int | None = None             # these three only for a draft
    draft_mode: str | None = None
    is_draft: Literal[True] | None = None
    reply_draft: ReplyDraft | None = None   # only for a message a draft answers


class Prefetched(Answer):
    ok: Literal[True]
    prefetched: bool                        # false: it gave way to another job on the account's gate


class SenderImagesBody(RequestBody):
    address: str | None = None              # left out is the use case's to word
    allow: Flag                             # true keeps the sender, false lets it go


class SenderImages(Answer):
    ok: Literal[True]
    address: str                            # as it is kept: trimmed, in lowercase
    allow: bool


# ── filing ───────────────────────────────────────────────────────────────────────────────────────────────────────────


class Filed(Answer):
    ok: Literal[True]
    msg: str
    undoable: bool
    status: str | None = None               # `queued` or `waiting`: the worker has it


class ManyFiled(Answer):
    ok: Literal[True]                       # some of them were: none is a 404 or a 409
    msg: str
    filed: list[Copy]                       # what left the lists
    count: int
    failed: int
    queued: int
    undoable: bool


class RowsFiled(ManyFiled):
    rows_failed: int
    partial: bool


class UndoBody(RequestBody):
    group: str | None = None                # omitted to undo the newest action


class TidyUndoBody(RequestBody):
    group: str | None = None                # names one run: anything else is the use case's `bad request`


class TidyItem(Answer):
    subject: str | None
    who: str | None


class TidyRun(Answer):
    """The newest run of Tidy that can still be taken back, or no group at all."""
    ok: Literal[True]
    group: str | None
    filed: int
    items: list[TidyItem]


class Undone(Answer):
    ok: Literal[True]
    label: str | None
    account: str | None
    folder: str | None
    remaining: int
    reversed: int | None = None             # these two only for a group
    failed: int | None = None


class NothingToUndo(Failure):
    """The stack is empty: any other 404 says what `Failure` says."""
    empty: Literal[True] | None = None


class Done(Answer):
    ok: Literal[True]


# ── the sync ─────────────────────────────────────────────────────────────────────────────────────────────────────────


class SyncStarted(Answer):
    ok: Literal[True]
    msg: str


class SyncRetried(Answer):
    ok: Literal[True]
    account: str


class AccountReconciled(Answer):
    account: str
    live: int
    stored: int
    ghosts: int
    pruned: int
    error: str | None
    folders: int


class Reconciled(Answer):
    ok: Literal[True]
    dry_run: bool
    results: list[AccountReconciled]
    total_ghosts: int
    total_pruned: int
    generated: str

"""What the page asks of the Mailbox: its lists, a message opened, filing and the sync."""
import re
import threading
import urllib.parse
from typing import Annotated

from fastapi import Query
from starlette.responses import Response

from mailmind.http import named, route
from mailmind.http.schemas.common import NoBody, NotJson, answers
from mailmind.http.schemas.mailbox import (
    BulkFileBody,
    BulkMoveBody,
    CopyBodyArgs,
    CopyDocumentArgs,
    DeleteFolderBody,
    Digest,
    Done,
    Filed,
    FlagBody,
    FolderChanged,
    FolderDeleted,
    FolderHoldsMail,
    FolderListArgs,
    FolderListing,
    Folders,
    Labels,
    ListedCopy,
    ListedCopyArgs,
    FoldersArgs,
    FoldersRefused,
    InboxesListing,
    ListArgs,
    ManyFiled,
    MessageOpened,
    MoveBody,
    MoveToBody,
    MutedListing,
    NewFolderBody,
    NamesAPending,
    NothingToUndo,
    PartArgs,
    PreviewArgs,
    Pending,
    Prefetched,
    ReconcileBody,
    RenameFolderBody,
    Reconciled,
    ReplyLaterListing,
    RowsFiled,
    SeenBody,
    SenderImages,
    SenderImagesBody,
    SnoozedListing,
    Stats,
    SyncRetried,
    SyncRetryBody,
    SyncStarted,
    Thread,
    ThreadArgs,
    TidyRun,
    TidyUndoBody,
    UndoBody,
    Undone,
    ViewCounts,
    WaitingListing,
    WaitingOnOthers,
)
from mailmind.kernel.errors import NotFound, Problem, Refused
from mailmind.platform import perimeter, profile


_FILED = answers(Filed)
_THREAD_FILED = answers(ManyFiled)


def _safe_filename(name):
    """Never trust an email-supplied filename: strip path + control/quote/CRLF chars."""
    name = (name or "attachment")
    name = name.split("/")[-1].split("\\")[-1]
    name = re.sub(r'[\x00-\x1f\x7f"\r\n]', "_", name).strip(" .") or "attachment"
    return name[:255]


def router(mailbox):
    r = route.router()

    @r.get("/api/digest", responses=answers(Digest))
    def digest():
        return mailbox.digest.answer()

    @r.get("/api/stats", responses=answers(Stats))
    def stats():
        return mailbox.stats.live()

    @r.get("/api/folders", responses=answers(Folders, {400: FoldersRefused}))
    def folders(args: Annotated[FoldersArgs, Query()]):
        if not args.account:
            raise Refused("account required", folders=[])
        return mailbox.folders.of_account(args.account)

    @r.get("/api/folders/across", responses=answers(ViewCounts))
    def folders_across():
        return mailbox.folders.across_accounts()

    @r.post("/api/folders/create", responses=answers(FolderChanged))
    def folder_create(body: NewFolderBody):
        return mailbox.folder_changes.create(body.account, body.name)

    @r.post("/api/folders/rename", responses=answers(FolderChanged))
    def folder_rename(body: RenameFolderBody):
        return mailbox.folder_changes.rename(body.account, body.folder, body.name)

    @r.post("/api/folders/delete", responses=answers(FolderDeleted, {409: FolderHoldsMail}))
    def folder_delete(body: DeleteFolderBody):
        return mailbox.folder_changes.delete(body.account, body.folder, bool(body.confirm))

    @r.get("/api/labels", responses=answers(Labels))         # a Gmail account's own labels: its lanes in the rail
    def labels(args: Annotated[FoldersArgs, Query()]):
        return mailbox.queries.labels(args.account)

    @r.get("/api/messages", responses=answers(FolderListing | SnoozedListing | MutedListing | WaitingListing | ReplyLaterListing))
    def messages(args: Annotated[FolderListArgs, Query()]):
        return mailbox.queries.messages_in(args.account, args.folder, args.offset, args.limit, group=(args.group == "thread"))

    @r.get("/api/inboxes", responses=answers(InboxesListing))
    def inboxes(args: Annotated[ListArgs, Query()]):
        return mailbox.queries.all_inboxes(args.offset, args.limit, group=(args.group == "thread"))

    @r.get("/api/waiting-on-others", responses=answers(WaitingOnOthers))
    def waiting_on_others():
        return mailbox.queries.waiting_on_others()

    @r.get("/api/thread", responses=answers(Thread))
    def thread(args: Annotated[ThreadArgs, Query()]):
        return mailbox.queries.thread_json(args.account, args.thread_id)

    @r.get("/api/pending", responses=answers(Pending))
    def pending():
        return mailbox.commands.list_open()

    def _part(pk, part_id):
        """A part of a message as a download, or what says why not. A part of any size goes: what one message may carry
        as it is sent (`MAX_ATTACH_BYTES`) is no limit on what a person was sent, and a part is never larger than its
        message, which was held whole to open it."""
        if not re.fullmatch(r"[0-9]+", part_id):   # only the part ids mime gives: `$` would let a newline after one through
            raise Refused("bad part id")
        found = mailbox.bodies.attachment(pk, part_id)
        if "error" in found:
            raise NotFound(found["error"])
        data = found["data"]
        ctype = (found["content_type"] or "application/octet-stream").split(";")[0].strip()
        # never inline-render active types from the top frame; force download regardless
        fn = _safe_filename(found["filename"])
        disp = "attachment; filename*=UTF-8''" + urllib.parse.quote(fn, safe="")
        # belt-and-braces: even if a browser ignores Content-Disposition, sandbox neuters it
        return Response(data, headers={"Content-Type": ctype, "Content-Security-Policy": "default-src 'none'; sandbox",
                                       "Content-Disposition": disp})

    def _document(answer, load_images):
        code, doc = answer
        return Response(doc.encode("utf-8", "replace"), code,
                        headers={"Content-Type": "text/html; charset=utf-8", **dict(perimeter.mail_frame_headers(load_images))})

    @r.get("/api/message/attachment/preview.html", responses=answers(NotJson))
    def attachment_preview(args: Annotated[PreviewArgs, Query()]):
        code, doc = mailbox.bodies.preview_document(args.key, args.folder, args.uid, args.part_id)
        return Response(doc.encode("utf-8", "replace"), code,
                        headers={"Content-Type": "text/html; charset=utf-8", **dict(perimeter.attachment_preview_headers())})

    @r.get("/api/message/attachment", responses=answers(NotJson))
    def copy_attachment(args: Annotated[PartArgs, Query()]):
        return _part(named.copy_pk(mailbox, args.key, args.folder, args.uid), args.part_id)

    @r.get("/api/message/row", responses=answers(ListedCopy))     # one message's row, as its folder lists it
    def listed_copy(args: Annotated[ListedCopyArgs, Query()]):
        return mailbox.queries.listed_copy(args.account, args.folder, args.uid, args.key)

    @r.get("/api/message/body", responses=answers(MessageOpened | Prefetched))
    def copy_body(args: Annotated[CopyBodyArgs, Query()]):
        return mailbox.bodies.message_body(named.copy_pk(mailbox, args.key, args.folder, args.uid),
                                           prefetch=(args.prefetch == "1"))

    @r.get("/api/message/body.html", responses=answers(NotJson))
    def copy_document(args: Annotated[CopyDocumentArgs, Query()]):
        load_images = args.images == "1"
        return _document(mailbox.bodies.copy_document(args.key, args.folder, args.uid, load_images), load_images)

    @r.post("/api/sender/images", responses=answers(SenderImages))    # always show this sender's images, or stop
    def sender_images(body: SenderImagesBody):
        return mailbox.image_senders.change(body.model_dump(exclude_unset=True))

    @r.post("/api/pending/retry", responses=answers(Done))
    def pending_retry(body: NamesAPending):
        return mailbox.filing.do_pending_retry(body.id)

    @r.post("/api/pending/discard", responses=answers(Done))
    def pending_discard(body: NamesAPending):
        return mailbox.filing.do_pending_discard(body.id)

    @r.post("/api/trash", responses=_FILED)
    def trash(body: MoveBody):
        return mailbox.filing.do_trash(named.with_copy(mailbox, body.model_dump(exclude_unset=True)))

    @r.post("/api/move", responses=_FILED)
    def move(body: MoveToBody):
        return mailbox.filing.do_move(named.with_copy(mailbox, body.model_dump(exclude_unset=True)))

    @r.post("/api/thread/move", responses=_THREAD_FILED)
    def thread_move(body: MoveToBody):
        return mailbox.filing.do_thread_file("/api/thread/move", named.with_copy(mailbox, body.model_dump(exclude_unset=True)))

    @r.post("/api/thread/archive", responses=_THREAD_FILED)
    def thread_archive(body: MoveBody):
        return mailbox.filing.do_thread_file("/api/thread/archive", named.with_copy(mailbox, body.model_dump(exclude_unset=True)))

    @r.post("/api/thread/trash", responses=_THREAD_FILED)
    def thread_trash(body: MoveBody):
        return mailbox.filing.do_thread_file("/api/thread/trash", named.with_copy(mailbox, body.model_dump(exclude_unset=True)))

    @r.post("/api/bulk/file", responses=answers(RowsFiled))
    def bulk_file(body: BulkFileBody):
        return mailbox.filing.file_many(body.model_dump(exclude_unset=True))

    @r.post("/api/bulk/move", responses=answers(RowsFiled))
    def bulk_move(body: BulkMoveBody):
        return mailbox.filing.move_many(body.model_dump(exclude_unset=True))

    @r.post("/api/flag", responses=_FILED)
    def flag(body: FlagBody):
        return mailbox.filing.do_write("/api/flag", named.with_copy(mailbox, body.model_dump(exclude_unset=True)))

    @r.post("/api/seen", responses=_FILED)
    def seen(body: SeenBody):
        return mailbox.filing.do_write("/api/seen", named.with_copy(mailbox, body.model_dump(exclude_unset=True)))

    @r.post("/api/archive", responses=_FILED)
    def archive(body: MoveBody):
        return mailbox.filing.do_write("/api/archive", named.with_copy(mailbox, body.model_dump(exclude_unset=True)))

    @r.post("/api/junk", responses=_FILED)
    def junk(body: MoveBody):
        return mailbox.filing.do_write("/api/junk", named.with_copy(mailbox, body.model_dump(exclude_unset=True)))

    @r.post("/api/undo", responses=answers(Undone, {404: NothingToUndo}))
    def undo(body: UndoBody):
        try:
            if body.group is not None:
                return mailbox.undo.undo_group(body.group)
            return mailbox.undo.undo_last()
        except (Problem, profile.ReadOnlyError):   # a read-only process asks no server: the read-only 409
            raise
        except Exception:                   # Undo logged it, and put it back for another try
            return route.problem(500, "couldn’t undo")

    @r.get("/api/tidy", responses=answers(TidyRun))
    def tidy():
        return mailbox.tidying.latest()

    @r.post("/api/tidy/undo", responses=answers(Undone, {404: NothingToUndo}))
    def tidy_undo(body: TidyUndoBody):
        try:
            return mailbox.tidying.undo(body.group)
        except (Problem, profile.ReadOnlyError):   # a read-only process asks no server: the read-only 409
            raise
        except Exception:                   # Undo logged it, and put it back for another try
            return route.problem(500, "couldn’t undo")

    @r.post("/api/refresh", responses=answers(SyncStarted))
    def refresh(body: NoBody):
        threading.Thread(target=mailbox.syncing.sync_once, daemon=True).start()
        return {"ok": True, "msg": "sync started"}

    @r.post("/api/reconcile", responses=answers(Reconciled))
    def reconcile(body: ReconcileBody):
        return mailbox.reconciler.do_reconcile(body.account, bool(body.dry_run))

    @r.post("/api/sync-retry-account", responses=answers(SyncRetried))
    def sync_retry(body: SyncRetryBody):
        return mailbox.syncing.do_sync_retry(body.model_dump(exclude_unset=True))

    return r

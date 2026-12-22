import AppKit
import XCTest

/// r on a message with a reply already saved to it opens that reply, with its words, never a second, empty one: after
/// MailMind opens again too, when all that remembers it is the server, whether the reply is kept on this Mac (the
/// journal, read only or not yet pushed) or already in the account's Drafts. Each test starts from a Composing of its
/// own, as a restart does, so nothing of a session before is there.
@MainActor
final class SavedReplyTests: XCTestCase {
    private let copy = MailCopy(Fixture.row(7))
    /// What a draft's save answers.
    nonisolated private static let saved =
        #"{"ok": true, "draft_id": 41, "version": 1, "message_id": "<d@example.test>", "pushed": true}"#

    /// A fresh Composing whose message names `saved` as its reply draft, and the draft it reopens.
    private func restarted(_ saved: API.ReplyDraft?, reopens draftId: Int = 41,
                           text: String = "Thursday works.") throws -> (Composing, FakeRoutes) {
        let composing = Composing()
        let routes = FakeRoutes()
        let opened = API.MessageOpened(
            account: Fixture.ada, attachments: [], blockedCssUrls: 0, blockedImages: 0, cc: "", date: "Mon", designed: false,
            folder: "INBOX", fromAddr: "bo@example.test", fromName: "Bo Brown", hasHtml: false, imagesAllowed: false, key: 7,
            messageId: "<m7@example.test>", ok: true, replyDraft: saved, replyTo: "", subject: "Lunch",
            text: "Thursday?", to: Fixture.ada, uid: 7)
        routes.answer(API.Get.MessageBody.path, String(decoding: try JSONEncoder().encode(opened), as: UTF8.self))
        let draft = API.DraftOpened(
            account: Fixture.ada, bcc: [], cc: [], draftId: draftId, files: [], inReplyTo: "<m7@example.test>",
            mode: .reply, notes: API.DraftNotes(bccDropped: 0, inline: 0, plain: false), ok: true, originalFrom: "",
            originalKey: 7, participants: [], references: "<m7@example.test>", replyTo: "", split: "",
            subject: "Re: Lunch", tailText: "\n\nThursday?", text: text, to: ["bo@example.test"], version: 3)
        routes.answer(API.Post.DraftResume.path, String(decoding: try JSONEncoder().encode(draft), as: UTF8.self))
        composing.use(routes, digest: Fixture.digest())
        return (composing, routes)
    }

    private func resumes(_ routes: FakeRoutes) -> [JSONValue] {
        routes.calls(to: API.Post.DraftResume.path).map(\.body)
    }

    func testRAfterARestartOpensTheReplyKeptOnThisMacInTheBox() async throws {
        let (composing, routes) = try restarted(API.ReplyDraft(draftId: 41, inDrafts: nil, more: 0))
        composing.openWindow = { _ in XCTFail("no window: the box") }
        composing.inlineSlot = copy

        let boxed = try await replied(composing, copy)
        XCTAssertTrue(composing.inline?.composer === boxed, "in the box")
        XCTAssertEqual(resumes(routes), [.object(["draft_id": .number(41)])], "opened by its id")
        XCTAssertTrue(boxed.body.hasPrefix("Thursday works."), "with its words")
        XCTAssertEqual(boxed.draftId, 41, "the same draft, so its saves go on to it")
        XCTAssertEqual(boxed.to.map(\.value), ["bo@example.test"])
        XCTAssertFalse(boxed.dirty, "nothing to save until an edit")
        XCTAssertNil(composing.notice, "nothing more to say")
        boxed.close(force: true)

        await composing.quickReply(copy, QuickReply.all[0])
        let quick = try XCTUnwrap(composing.inline?.composer)
        XCTAssertTrue(quick.body.hasPrefix("Yes, that works for me."), "a quick reply's line starts a reply of its own")
        XCTAssertNil(quick.draftId)
        XCTAssertEqual(resumes(routes).count, 1, "and leaves the saved one in Drafts")
        quick.close(force: true)
    }

    func testRAfterARestartOpensTheReplyInDraftsByItsCopyAndSaysHowManyMore() async throws {
        let saved = API.ReplyDraft(draftId: nil, inDrafts: API.Copy(folder: "Drafts", key: 9, uid: 3), more: 1)
        let (composing, routes) = try restarted(saved, reopens: 52)
        composing.openWindow = { _ in XCTFail("no window: the box") }
        composing.inlineSlot = copy

        let boxed = try await replied(composing, copy)
        XCTAssertEqual(resumes(routes), [.object(["folder": .string("Drafts"), "key": .number(9), "uid": .number(3)])])
        XCTAssertEqual(boxed.draftId, 52)
        XCTAssertTrue(boxed.body.hasPrefix("Thursday works."))
        XCTAssertEqual(composing.notice?.text, "There’s 1 more draft reply to this message in Drafts.")
        boxed.close(force: true)
    }

    func testReplyAllAfterARestartOpensTheSavedReplyInItsWindowWithTheNote() async throws {
        let (composing, routes) = try restarted(API.ReplyDraft(draftId: 41, inDrafts: nil, more: 2))
        var windows: [UUID] = []
        composing.openWindow = { windows.append($0) }

        let reply = try await replied(composing, copy, all: true)
        XCTAssertEqual(windows, [reply.id], "in a window")
        XCTAssertEqual(resumes(routes).count, 1)
        XCTAssertEqual(reply.draftId, 41)
        XCTAssertEqual(reply.note, "There are 2 more draft replies to this message in Drafts.")
        reply.close(force: true)
    }

    func testASavedReplyThatHasGoneSinceOpensANewOne() async throws {
        let (composing, routes) = try restarted(API.ReplyDraft(draftId: 41, inDrafts: nil, more: 0))
        routes.answer(API.Post.DraftResume.path) { _ in throw FakeRoutes.problem(404, "That draft is no longer in Drafts.") }
        composing.openWindow = { _ in XCTFail("no window: the box") }
        composing.inlineSlot = copy

        let boxed = try await replied(composing, copy)
        XCTAssertEqual(resumes(routes).count, 1, "asked for")
        XCTAssertNil(boxed.draftId, "gone: a new reply")
        XCTAssertEqual(boxed.subject, "Re: Lunch")
        XCTAssertNil(composing.notice, "nothing to say of it")
        boxed.close(force: true)
    }

    func testASavedReplyThatCantOpenSaysItWaitsInDraftsAndOpensNoEmptyReply() async throws {
        let (composing, routes) = try restarted(API.ReplyDraft(draftId: 41, inDrafts: nil, more: 0))
        composing.openWindow = { _ in XCTFail("no reply opens") }
        composing.inlineSlot = copy

        routes.answer(API.Post.DraftResume.path) { _ in
            throw FakeRoutes.problem(503, "Couldn’t load this draft from the mail server. Try again in a moment.")
        }
        let offline = await composing.reply(copy)
        XCTAssertNil(offline)
        XCTAssertNil(composing.inline, "no empty reply in the box")
        XCTAssertEqual(composing.notice?.text, "A draft reply to this message is waiting in Drafts. "
            + "Couldn’t load this draft from the mail server. Try again in a moment.")
        XCTAssertEqual(composing.notice?.refused, true)

        routes.answer(API.Post.DraftResume.path) { _ in
            throw FakeRoutes.problem(409, "That draft has reached the server. Open it from Drafts.")
        }
        let reached = await composing.reply(copy)
        XCTAssertNil(reached)
        XCTAssertNil(composing.inline)
        XCTAssertEqual(composing.notice?.text, "A draft reply to this message is waiting in Drafts. Open it from there.")
    }

    /// In a session, a reply closed in the box opens there again from what the session kept, asking nothing of the
    /// server; once a send or discard has taken it, the message names none and r opens a new one.
    func testInASessionTheBoxKeepsItsOwnAndANewOneOpensOnceNoneIsSaved() async throws {
        let (composing, routes) = try restarted(nil)
        routes.answer(API.Post.Draft.path, Self.saved)
        composing.openWindow = { _ in XCTFail("no window") }
        composing.inlineSlot = copy
        let boxed = try await replied(composing, copy)
        boxed.setBody("Thursday works.", selection: NSRange(location: 15, length: 0))
        XCTAssertTrue(composing.escapeInBox())
        await eventually("closed, saved") { composing.notice?.text == "Saved to Drafts" }

        let again = try await replied(composing, copy)
        XCTAssertEqual(again.draftId, 41)
        XCTAssertTrue(again.body.hasPrefix("Thursday works."))
        XCTAssertTrue(resumes(routes).isEmpty, "the session's own: nothing asked of the server")
        again.close(force: true)
    }

    /// Mail that comes in the conversation takes no reply out from under the person writing it: the box and r stay with
    /// the message it answers, and go on with its words closed there. Opened anew, the conversation answers what came.
    func testAReplyBegunInTheBoxKeepsItsMessageAsMailComesInTheConversation() async throws {
        let (composing, routes) = try restarted(nil)
        routes.answer(API.Post.Draft.path, Self.saved)
        let copy = copy
        let member = { (key: Int) in
            API.ThreadMessage(answered: false, draft: false, flagged: false, folder: copy.folder, hasAttach: false,
                              isJunk: false, key: key, seen: true, sentTo: [], sentToMore: 0, snippet: "",
                              subject: "Lunch", uid: key == copy.key ? copy.uid : key, when: "")
        }
        let answer = { (keys: [Int]) throws in
            let thread = API.Thread(account: copy.account, count: keys.count, items: keys.map(member), ok: true,
                                    replyKey: keys.last, threadId: "t1")
            routes.answer(API.Get.Thread.path, String(decoding: try JSONEncoder().encode(thread), as: UTF8.self))
        }
        let later = copy.key + 1
        try answer([copy.key])
        let conversation = ConversationModel(routes: routes, account: copy.account, id: "t1", profile: { nil })
        await conversation.load()
        XCTAssertEqual(composing.answering(in: conversation)?.copy, copy)
        conversation.boxAnswered = copy.key      // the reader shows its box for it
        composing.inlineSlot = copy
        let boxed = try await replied(composing, copy)
        boxed.setBody("Thursday works.", selection: NSRange(location: 15, length: 0))
        try answer([copy.key, later])
        await conversation.load()
        XCTAssertEqual(composing.answering(in: conversation)?.copy, copy, "the one being written to")
        XCTAssertTrue(composing.writes(to: copy))
        XCTAssertTrue(composing.escapeInBox())
        await eventually("closed, saved") { composing.notice?.text == "Saved to Drafts" }
        XCTAssertFalse(composing.writes(to: copy))
        XCTAssertEqual(composing.answering(in: conversation)?.copy, copy, "its words are kept: r goes on with them")

        let anew = ConversationModel(routes: routes, account: copy.account, id: "t1", profile: { nil })
        await anew.load()
        XCTAssertEqual(composing.answering(in: anew)?.member.key, later)
    }

    /// A reply closed in a window and r at once: the message is read only once the closing save has landed, so it
    /// names that reply, never a second one.
    func testRWaitsForTheReplyJustClosedToBeSaved() async throws {
        let (composing, routes) = try restarted(API.ReplyDraft(draftId: 41, inDrafts: nil, more: 0)), gate = Gate()
        routes.on("POST", API.Post.Draft.path) { _ in
            await gate.passes()
            return FakeCore.ok(Data(Self.saved.utf8))
        }
        composing.openWindow = { _ in }
        var seed = ComposeSeed()
        seed.mode = .reply
        seed.origKey = 7
        seed.to = ["bo@example.test"]
        seed.subject = "Re: Lunch"
        let first = try XCTUnwrap(composing.open(seed))
        first.setBody("Thursday works.", selection: NSRange(location: 15, length: 0))
        first.close()

        let answering = Task { try await replied(composing, copy) }
        await eventually("the closing save asked") { routes.calls(to: API.Post.Draft.path).count == 1 }
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(routes.calls(to: API.Get.MessageBody.path).isEmpty, "saved, then read")
        gate.open()
        let again = try await answering.value
        XCTAssertEqual(again.draftId, 41)
        again.close(force: true)
    }
}

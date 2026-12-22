import Foundation
import XCTest

/// The core as the composer's tests stand in for it: a path answers JSON made from the body it was sent, or a refusal
/// thrown.
final class FakeRoutes: FakeCore, @unchecked Sendable {
    struct Call {
        let path: String
        let query: [String: String]
        let body: JSONValue
        let overLimit: Bool
    }

    /// What `path` answers: JSON made from the body it was sent, or the problem thrown.
    func answer(_ path: String, _ make: @escaping @Sendable (JSONValue) throws -> String) {
        for method in ["GET", "POST"] {
            on(method, path) { asked in
                do {
                    return FakeCore.ok(Data(try make(Self.json(asked.body)).utf8))
                } catch let problem as Problem {
                    return CoreAnswer(problem)
                } catch {
                    return FakeCore.refused(500, "\(error)")
                }
            }
        }
    }

    func answer(_ path: String, _ json: String) {
        answer(path) { _ in json }
    }

    var calls: [Call] {
        asked.map { Call(path: $0.path, query: $0.query, body: Self.json($0.body), overLimit: $0.overLimit) }
    }

    func calls(to path: String) -> [Call] { calls.filter { $0.path == path } }

    private static func json(_ body: Data) -> JSONValue {
        (try? JSONDecoder().decode(JSONValue.self, from: body)) ?? .null
    }

    /// A refusal as the core would send it, said by its title alone.
    static func problem(_ status: UInt16, _ title: String) -> Problem {
        Problem(CoreAnswer(status: status, contentType: "application/problem+json", headers: [],
                           body: Data(#"{"title": "\#(title)", "status": \#(status)}"#.utf8)))
    }

    /// Today's AI limit reached, as the core says it: $15.25 spent of $15.
    static let overLimit = Problem(CoreAnswer(status: 402, contentType: "application/problem+json", headers: [], body: Data(#"""
        {"type": "/problems/over-limit", "title": "Over the daily AI limit", "status": 402,
         "detail": "today's AI spending has reached the daily limit", "over_limit": true,
         "spent_micros": 15250000, "limit_micros": 15000000}
        """#.utf8)))
}

extension CoreAnswer {
    /// The answer a refusal is read from.
    init(_ problem: Problem) {
        var fields = problem.more
        fields["type"] = .string(problem.type)
        fields["title"] = .string(problem.title)
        fields["status"] = .number(Double(problem.status))
        fields["detail"] = problem.detail.map(JSONValue.string)
        self.init(status: UInt16(problem.status), contentType: "application/problem+json", headers: [],
                  body: try! JSONEncoder().encode(JSONValue.object(fields)))
    }
}

extension JSONValue {
    /// A field of an object, or nil.
    subscript(_ name: String) -> JSONValue? {
        if case .object(let fields) = self { return fields[name] }
        return nil
    }

    var string: String? {
        if case .string(let value) = self { return value }
        return nil
    }

    var number: Double? {
        if case .number(let value) = self { return value }
        return nil
    }

    var strings: [String]? {
        if case .array(let items) = self { return items.compactMap(\.string) }
        return nil
    }
}

/// Wait, a little at a time, until `done` holds, or fail after a while.
@MainActor
func eventually(_ what: String = "it to happen", within seconds: Double = 3, file: StaticString = #filePath,
                line: UInt = #line, _ done: () -> Bool) async
{
    let end = Date().addingTimeInterval(seconds)
    while !done() {
        if Date() > end {
            XCTFail("waited for \(what)", file: file, line: line)
            return
        }
        try? await Task.sleep(for: .milliseconds(20))
    }
}

/// A message as `/api/message/body` opens it, with only what a test names.
func opened(account: String = "ada@example.test", from: String = "bo@example.test", to: String = "ada@example.test",
            cc: String = "", replyTo: String = "", subject: String = "Plans", text: String = "Hello",
            attachments: [API.AttachmentPart] = [], key: Int = 7) -> API.MessageOpened
{
    API.MessageOpened(account: account, attachments: attachments, blockedCssUrls: 0, blockedImages: 0, cc: cc,
                      date: "Mon, 2 Nov 2026 12:00", designed: false, folder: "INBOX", fromAddr: from, fromName: "Bo", hasHtml: false,
                      imagesAllowed: false, key: key, messageId: "<m\(key)@example.test>", ok: true, replyTo: replyTo, subject: subject,
                      text: text, to: to, uid: key)
}
